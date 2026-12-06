//! The interpreter. Executes validated bytecode directly.
//!
//! - No control stack: branches look up the side table built by `validate`
//! - No Rust recursion: calls are an explicit frame stack, and exceeding the
//!   depth limit returns `Exhausted` (which is what `assert_exhaustion` checks)
//! - Operands are untyped 64-bit slots; validation has already checked the types
//! - All arithmetic wraps, with `wrapping_*` spelled out (`runtime/AGENTS.md`)

use crate::arena::Arena;
use crate::config::Config;
use crate::error::{Error, Result, Trap};
use crate::float;
use crate::instance::{Instance, Memory, NO_FUNC, Resolver};
use crate::validate::FuncInfo;

/// Call frame.
#[derive(Clone, Copy, Default)]
pub(crate) struct Frame {
    pub(crate) func: u32,
    pub(crate) pc: u32,
    pub(crate) locals: u32,
    pub(crate) ret: u32,
}

/// Working memory for execution. The port allocates it from the arena and reuses it.
pub struct Exec<'a> {
    pub(crate) stack: &'a mut [u64],
    pub(crate) frames: &'a mut [Frame],
    pub(crate) peak: Peak,
}

/// The most of `Exec` that the calls so far needed, in the units of `Config`.
///
/// Recorded once per function entry, not per instruction, so it costs nothing
/// in the opcode loop.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Peak {
    /// Deepest call chain, the exported function counting as 1: the smallest
    /// `max_call_depth` these calls fit in.
    pub call_depth: u32,
    /// Most operand stack slots reserved at once (each frame reserves its
    /// locals and its validated maximum height on entry): the smallest
    /// `operand_stack_slots` these calls fit in.
    pub operand_slots: u32,
}

impl<'a> Exec<'a> {
    /// Allocates according to the config.
    pub fn new(cfg: &Config, arena: &mut Arena<'a>) -> Result<Self> {
        Ok(Exec {
            stack: arena.alloc(cfg.operand_stack_slots, 0u64)?,
            frames: arena.alloc(cfg.max_call_depth, Frame::default())?,
            peak: Peak::default(),
        })
    }

    /// The peak over every `invoke` since `new`, trapped calls included.
    #[must_use]
    pub fn peak(&self) -> Peak {
        self.peak
    }
}

// ---------------------------------------------------------------- read helpers

/// Reads a LEB128. Values that fit in one byte (most immediates) are returned
/// inline; only longer encodings take the slow path (`*_slow`). Entering the
/// loop every time cost a little over 10% of run time in a host profile
/// (docs/TODO.md §4).
#[inline(always)]
pub(crate) fn leb_u32(body: &[u8], pc: &mut usize) -> u32 {
    match body.get(*pc) {
        Some(&b) if b < 0x80 => {
            *pc += 1;
            u32::from(b)
        }
        _ => leb_u32_slow(body, pc),
    }
}

#[inline(always)]
pub(crate) fn leb_u64(body: &[u8], pc: &mut usize) -> u64 {
    match body.get(*pc) {
        Some(&b) if b < 0x80 => {
            *pc += 1;
            u64::from(b)
        }
        _ => leb_u64_slow(body, pc),
    }
}

/// A one-byte signed LEB is 7-bit two's complement (bit 6 is the sign).
#[inline(always)]
pub(crate) fn leb_i32(body: &[u8], pc: &mut usize) -> i32 {
    match body.get(*pc) {
        Some(&b) if b < 0x80 => {
            *pc += 1;
            (i32::from(b) << 25) >> 25
        }
        _ => leb_i32_slow(body, pc),
    }
}

#[inline(always)]
pub(crate) fn leb_i64(body: &[u8], pc: &mut usize) -> i64 {
    match body.get(*pc) {
        Some(&b) if b < 0x80 => {
            *pc += 1;
            (i64::from(b) << 57) >> 57
        }
        _ => leb_i64_slow(body, pc),
    }
}

/// LEB of two or more bytes (slow path). Validated, so always well-formed; only
/// an out-of-range read yields 0.
#[cold]
#[inline(never)]
fn leb_u32_slow(body: &[u8], pc: &mut usize) -> u32 {
    let mut r = 0u32;
    let mut s = 0u32;
    loop {
        let b = *body.get(*pc).unwrap_or(&0);
        *pc += 1;
        r |= u32::from(b & 0x7f) << s;
        if b & 0x80 == 0 {
            return r;
        }
        s += 7;
        if s >= 32 {
            return r;
        }
    }
}

#[cold]
#[inline(never)]
fn leb_u64_slow(body: &[u8], pc: &mut usize) -> u64 {
    let mut r = 0u64;
    let mut s = 0u32;
    loop {
        let b = *body.get(*pc).unwrap_or(&0);
        *pc += 1;
        r |= u64::from(b & 0x7f) << s;
        if b & 0x80 == 0 {
            return r;
        }
        s += 7;
        if s >= 64 {
            return r;
        }
    }
}

#[cold]
#[inline(never)]
fn leb_i32_slow(body: &[u8], pc: &mut usize) -> i32 {
    let mut r = 0u32;
    let mut s = 0u32;
    loop {
        let b = *body.get(*pc).unwrap_or(&0);
        *pc += 1;
        r |= u32::from(b & 0x7f) << s;
        s += 7;
        if b & 0x80 == 0 {
            if b & 0x40 != 0 && s < 32 {
                r |= u32::MAX << s;
            }
            return r as i32;
        }
        if s >= 32 {
            return r as i32;
        }
    }
}

#[cold]
#[inline(never)]
fn leb_i64_slow(body: &[u8], pc: &mut usize) -> i64 {
    let mut r = 0u64;
    let mut s = 0u32;
    loop {
        let b = *body.get(*pc).unwrap_or(&0);
        *pc += 1;
        r |= u64::from(b & 0x7f) << s;
        s += 7;
        if b & 0x80 == 0 {
            if b & 0x40 != 0 && s < 64 {
                r |= u64::MAX << s;
            }
            return r as i64;
        }
        if s >= 64 {
            return r as i64;
        }
    }
}

/// Skips a block type immediate.
#[inline]
pub(crate) fn skip_block_type(body: &[u8], pc: &mut usize) {
    let b = *body.get(*pc).unwrap_or(&0);
    if b == 0x40 || (0x7c..=0x7f).contains(&b) {
        *pc += 1;
    } else {
        leb_i64(body, pc);
    }
}

/// Reads a `memarg`. The alignment is unused and discarded.
#[inline(always)]
pub(crate) fn memarg(body: &[u8], pc: &mut usize) -> u32 {
    leb_u32(body, pc);
    leb_u64(body, pc) as u32
}

// ---------------------------------------------------------------- memory

#[inline]
pub(crate) fn load_at<'x>(
    mem: &'x Memory<'_>,
    addr: u32,
    offset: u32,
    n: usize,
) -> Result<&'x [u8]> {
    let a = u64::from(addr) + u64::from(offset);
    let end = a + n as u64;
    if end > mem.len() as u64 {
        return Err(Error::Trap(Trap::MemoryOutOfBounds));
    }
    Ok(&mem.bytes()[a as usize..end as usize])
}

#[inline]
pub(crate) fn store_at(mem: &mut Memory<'_>, addr: u32, offset: u32, src: &[u8]) -> Result<()> {
    let a = u64::from(addr) + u64::from(offset);
    let end = a + src.len() as u64;
    if end > mem.len() as u64 {
        return Err(Error::Trap(Trap::MemoryOutOfBounds));
    }
    mem.bytes_mut()[a as usize..end as usize].copy_from_slice(src);
    Ok(())
}

/// `at .. at + n` when it lies within `len` bytes. The sum is taken in
/// `u64`: in `usize` it wraps on the 32-bit boards and passes the check
/// (docs/decisions.md P-07).
#[inline]
fn span(at: u32, n: u32, len: usize) -> Result<core::ops::Range<usize>> {
    let end = u64::from(at) + u64::from(n);
    if end > len as u64 {
        return Err(Error::Trap(Trap::MemoryOutOfBounds));
    }
    Ok(at as usize..end as usize)
}

/// The memory, for the bulk instructions (validation proves there is one).
fn memory<'x, 'a>(inst: &'x mut Instance<'_, 'a>) -> Result<&'x mut Memory<'a>> {
    inst.memory.as_mut().ok_or(Error::Invalid("unknown memory"))
}

/// `memory.init` of data segment `d`, shared by both tiers so their traps
/// cannot drift apart (docs/decisions.md D-10).
pub(crate) fn memory_init(
    inst: &mut Instance<'_, '_>,
    d: usize,
    dst: u32,
    src: u32,
    n: u32,
) -> Result<()> {
    let seg = if inst.dropped_data[d] {
        &[][..]
    } else {
        inst.module.datas[d].bytes
    };
    let from = span(src, n, seg.len())?;
    let m = memory(inst)?;
    let to = span(dst, n, m.len())?;
    m.bytes_mut()[to].copy_from_slice(&seg[from]);
    Ok(())
}

/// `memory.copy`, shared by both tiers.
pub(crate) fn memory_copy(inst: &mut Instance<'_, '_>, dst: u32, src: u32, n: u32) -> Result<()> {
    let m = memory(inst)?;
    let from = span(src, n, m.len())?;
    let to = span(dst, n, m.len())?;
    m.bytes_mut().copy_within(from, to.start);
    Ok(())
}

/// `memory.fill`, shared by both tiers.
pub(crate) fn memory_fill(inst: &mut Instance<'_, '_>, dst: u32, v: u8, n: u32) -> Result<()> {
    let m = memory(inst)?;
    let to = span(dst, n, m.len())?;
    m.bytes_mut()[to].fill(v);
    Ok(())
}

/// Trapping float-to-integer conversion. Out of range and NaN trap.
/// `lo` is inclusive, `hi` exclusive. The bounds are powers of two, so f64
/// represents them exactly.
#[inline]
pub(crate) fn trunc_check(x: f64, lo: f64, hi: f64) -> Result<f64> {
    if x.is_nan() {
        return Err(Error::Trap(Trap::InvalidConversionToInteger));
    }
    let t = float::trunc_f64(x);
    if !(t >= lo && t < hi) {
        return Err(Error::Trap(Trap::IntegerOverflow));
    }
    Ok(t)
}

// ---------------------------------------------------------------- execution

/// Calls an exported function.
///
/// `args` / `results` are untyped slots: an i32 goes in the low 32 bits, and an
/// f32 puts its bit pattern in the low 32 bits.
pub fn invoke(
    inst: &mut Instance<'_, '_>,
    exec: &mut Exec<'_>,
    resolver: &mut dyn Resolver,
    func: u32,
    args: &[u64],
    results: &mut [u64],
) -> Result<()> {
    let ty = inst
        .module
        .func_type(func)
        .ok_or(Error::Invalid("unknown function"))?;
    if args.len() != ty.param_count() || results.len() < ty.result_count() {
        return Err(Error::Invalid("wrong arity"));
    }

    let stack = &mut *exec.stack;
    let frames = &mut *exec.frames;
    let peak = &mut exec.peak;
    if args.len() > stack.len() {
        return Err(Error::Exhausted("operand stack overflow"));
    }
    stack[..args.len()].copy_from_slice(args);
    let mut sp = args.len();

    // Calling a host function directly.
    if func < inst.module.imported_funcs {
        let host = inst.host_funcs[func as usize];
        let nres = ty.result_count();
        let (a, rest) = stack.split_at_mut(sp);
        let mem: &mut [u8] = match inst.memory.as_mut() {
            Some(m) => m.bytes_mut(),
            None => &mut [],
        };
        resolver.call(host, &a[sp - args.len()..], &mut rest[..nres], mem)?;
        results[..nres].copy_from_slice(&rest[..nres]);
        return Ok(());
    }

    #[cfg(feature = "jit")]
    if let Some(jit) = inst.jit {
        let n = ty.result_count();
        crate::jit::invoke(inst, jit, resolver, stack, frames, peak, func, args.len())?;
        results[..n].copy_from_slice(&stack[..n]);
        return Ok(());
    }

    let mut nframes = 0usize;
    let mut cur = enter(
        inst,
        stack,
        &mut sp,
        func,
        args.len(),
        ty.result_count(),
        &mut nframes,
        frames,
        peak,
    )?;

    run(
        inst,
        resolver,
        stack,
        frames,
        &mut sp,
        &mut nframes,
        &mut cur,
        peak,
    )?;

    let n = ty.result_count();
    results[..n].copy_from_slice(&stack[sp - n..sp]);
    Ok(())
}

/// Position within the executing function.
#[derive(Clone, Copy)]
struct Cursor<'m> {
    func: u32,
    body: &'m [u8],
    pc: usize,
    info: FuncInfo,
    locals: usize,
    ret: usize,
}

/// Enters a function. The arguments are already on top of the stack.
///
/// `nparams` / `nresults` come from the caller, which already looked up the
/// type of `func` (so the type is not looked up twice per call).
#[allow(clippy::too_many_arguments)]
fn enter<'m>(
    inst: &Instance<'m, '_>,
    stack: &mut [u64],
    sp: &mut usize,
    func: u32,
    nparams: usize,
    nresults: usize,
    nframes: &mut usize,
    frames: &mut [Frame],
    peak: &mut Peak,
) -> Result<Cursor<'m>> {
    if *nframes >= frames.len() {
        return Err(Error::Exhausted("call stack exhausted"));
    }
    let defined = (func - inst.module.imported_funcs) as usize;
    let info = *inst
        .validated
        .funcs
        .get(defined)
        .ok_or(Error::Invalid("unknown function"))?;
    let code = *inst
        .module
        .code
        .get(defined)
        .ok_or(Error::Invalid("unknown function"))?;

    let locals = *sp - nparams;
    let slots = info.frame_slots as usize;
    // Check up front that the most this frame can push fits. Once past this
    // point, every push and local write stays in bounds.
    let reserved = locals + slots + info.max_stack as usize;
    // Before the check below, so an operand stack overflow still reports the
    // size it needed. A call past `max_call_depth` stops before getting here
    // and leaves `call_depth` at the limit.
    peak.call_depth = peak.call_depth.max(*nframes as u32 + 1);
    peak.operand_slots = peak.operand_slots.max(reserved as u32);
    if reserved > stack.len() {
        return Err(Error::Exhausted("operand stack overflow"));
    }
    // Declared locals start as 0.
    for i in nparams..slots {
        stack[locals + i] = 0;
    }
    *sp = locals + slots;

    Ok(Cursor {
        func,
        body: code.body,
        pc: 0,
        info,
        locals,
        ret: nresults,
    })
}

#[allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    clippy::too_many_arguments
)]
fn run<'m>(
    inst: &mut Instance<'m, '_>,
    resolver: &mut dyn Resolver,
    stack: &mut [u64],
    frames: &mut [Frame],
    sp_out: &mut usize,
    nframes: &mut usize,
    cur_out: &mut Cursor<'m>,
    peak: &mut Peak,
) -> Result<()> {
    let mut sp = *sp_out;
    let mut cur = *cur_out;

    loop {
        let pc0 = cur.pc;
        let op = *cur.body.get(cur.pc).unwrap_or(&0x0b);
        cur.pc += 1;

        macro_rules! pop {
            () => {{
                sp -= 1;
                stack[sp]
            }};
        }
        macro_rules! push {
            ($v:expr) => {{
                stack[sp] = $v;
                sp += 1;
            }};
        }
        macro_rules! mem {
            () => {
                inst.memory
                    .as_mut()
                    .ok_or(Error::Invalid("unknown memory"))?
            };
        }

        match op {
            // --- control ---
            0x00 => return Err(Error::Trap(Trap::Unreachable)),
            0x01 => {}
            0x02 | 0x03 => skip_block_type(cur.body, &mut cur.pc),
            0x04 => {
                skip_block_type(cur.body, &mut cur.pc);
                let c = pop!() as u32;
                if c == 0 {
                    let b = inst
                        .validated
                        .branch(&cur.info, pc0 as u32, 0)
                        .ok_or(Error::Invalid("missing side table entry"))?;
                    cur.pc = b.target as usize;
                }
            }
            0x05 => {
                let b = inst
                    .validated
                    .branch(&cur.info, pc0 as u32, 0)
                    .ok_or(Error::Invalid("missing side table entry"))?;
                cur.pc = b.target as usize;
            }
            0x0b => {
                // Only the end of the function returns. A block's end does nothing.
                if cur.pc >= cur.body.len()
                    && finish_frame(inst, &mut cur, stack, &mut sp, frames, nframes)
                {
                    break;
                }
            }
            0x0c..=0x0e => {
                let n = match op {
                    0x0c => {
                        leb_u32(cur.body, &mut cur.pc);
                        0
                    }
                    0x0d => {
                        leb_u32(cur.body, &mut cur.pc);
                        let c = pop!() as u32;
                        if c == 0 {
                            continue;
                        }
                        0
                    }
                    _ => {
                        let count = leb_u32(cur.body, &mut cur.pc);
                        let idx = pop!() as u32;
                        if idx < count {
                            idx as usize
                        } else {
                            count as usize
                        }
                    }
                };
                let b = *inst
                    .validated
                    .branch(&cur.info, pc0 as u32, n)
                    .ok_or(Error::Invalid("missing side table entry"))?;
                do_branch(&mut cur, stack, &mut sp, b.target, b.keep, b.drop);
                if cur.pc >= cur.body.len()
                    && finish_frame(inst, &mut cur, stack, &mut sp, frames, nframes)
                {
                    break;
                }
            }
            0x0f => {
                // return: keep only the results and close the frame.
                let n = cur.ret;
                stack.copy_within(sp - n..sp, cur.locals);
                sp = cur.locals + n;
                if finish_return(inst, &mut cur, frames, nframes) {
                    break;
                }
            }
            0x10 => {
                let f = leb_u32(cur.body, &mut cur.pc);
                call(
                    inst, resolver, stack, &mut sp, frames, nframes, &mut cur, f, peak,
                )?;
            }
            0x11 => {
                let t = leb_u32(cur.body, &mut cur.pc);
                leb_u32(cur.body, &mut cur.pc); // table index (validated to be 0)
                let i = pop!() as u32;
                let slot = *inst
                    .table
                    .get(i as usize)
                    .ok_or(Error::Trap(Trap::TableOutOfBounds))?;
                if slot == NO_FUNC {
                    return Err(Error::Trap(Trap::UninitializedElement));
                }
                let want = inst
                    .module
                    .types
                    .get(t as usize)
                    .ok_or(Error::Invalid("unknown type"))?;
                let got = inst
                    .module
                    .func_type(slot)
                    .ok_or(Error::Trap(Trap::UndefinedElement))?;
                if !want.matches(&got) {
                    return Err(Error::Trap(Trap::IndirectCallTypeMismatch));
                }
                call(
                    inst, resolver, stack, &mut sp, frames, nframes, &mut cur, slot, peak,
                )?;
            }

            // --- parametric ---
            0x1a => {
                sp -= 1;
            }
            0x1b => {
                let c = pop!() as u32;
                let b = pop!();
                let a = pop!();
                push!(if c != 0 { a } else { b });
            }

            // --- variables ---
            0x20 => {
                let i = leb_u32(cur.body, &mut cur.pc) as usize;
                push!(stack[cur.locals + i]);
            }
            0x21 => {
                let i = leb_u32(cur.body, &mut cur.pc) as usize;
                let v = pop!();
                stack[cur.locals + i] = v;
            }
            0x22 => {
                let i = leb_u32(cur.body, &mut cur.pc) as usize;
                let v = stack[sp - 1];
                stack[cur.locals + i] = v;
            }
            0x23 => {
                let i = leb_u32(cur.body, &mut cur.pc) as usize;
                push!(inst.globals[i]);
            }
            0x24 => {
                let i = leb_u32(cur.body, &mut cur.pc) as usize;
                let v = pop!();
                inst.globals[i] = v;
            }

            // --- loads ---
            0x28 => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 4)?;
                push!(u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            }
            0x29 => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 8)?;
                push!(u64::from_le_bytes([
                    b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]
                ]));
            }
            0x2a => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 4)?;
                push!(u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            }
            0x2b => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 8)?;
                push!(u64::from_le_bytes([
                    b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]
                ]));
            }
            0x2c => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 1)?;
                push!(u64::from(i32::from(b[0] as i8) as u32));
            }
            0x2d => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 1)?;
                push!(u64::from(b[0]));
            }
            0x2e => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 2)?;
                push!(u64::from(i32::from(i16::from_le_bytes([b[0], b[1]])) as u32));
            }
            0x2f => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 2)?;
                push!(u64::from(u16::from_le_bytes([b[0], b[1]])));
            }
            0x30 => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 1)?;
                push!(i64::from(b[0] as i8) as u64);
            }
            0x31 => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 1)?;
                push!(u64::from(b[0]));
            }
            0x32 => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 2)?;
                push!(i64::from(i16::from_le_bytes([b[0], b[1]])) as u64);
            }
            0x33 => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 2)?;
                push!(u64::from(u16::from_le_bytes([b[0], b[1]])));
            }
            0x34 => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 4)?;
                push!(i64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])) as u64);
            }
            0x35 => {
                let o = memarg(cur.body, &mut cur.pc);
                let a = pop!() as u32;
                let b = load_at(mem!(), a, o, 4)?;
                push!(u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            }

            // --- stores ---
            0x36 | 0x38 => {
                let o = memarg(cur.body, &mut cur.pc);
                let v = pop!() as u32;
                let a = pop!() as u32;
                store_at(mem!(), a, o, &v.to_le_bytes())?;
            }
            0x37 | 0x39 => {
                let o = memarg(cur.body, &mut cur.pc);
                let v = pop!();
                let a = pop!() as u32;
                store_at(mem!(), a, o, &v.to_le_bytes())?;
            }
            0x3a | 0x3c => {
                let o = memarg(cur.body, &mut cur.pc);
                let v = pop!() as u8;
                let a = pop!() as u32;
                store_at(mem!(), a, o, &[v])?;
            }
            0x3b | 0x3d => {
                let o = memarg(cur.body, &mut cur.pc);
                let v = pop!() as u16;
                let a = pop!() as u32;
                store_at(mem!(), a, o, &v.to_le_bytes())?;
            }
            0x3e => {
                let o = memarg(cur.body, &mut cur.pc);
                let v = pop!() as u32;
                let a = pop!() as u32;
                store_at(mem!(), a, o, &v.to_le_bytes())?;
            }

            0x3f => {
                cur.pc += 1; // 0x00
                let p = mem!().pages();
                push!(u64::from(p));
            }
            0x40 => {
                cur.pc += 1; // 0x00
                let d = pop!() as u32;
                // -1 on failure (docs/abi-spec.md §6.2).
                let r = mem!().grow(d).unwrap_or(-1i32 as u32);
                push!(u64::from(r));
            }

            // --- constants ---
            0x41 => {
                let v = leb_i32(cur.body, &mut cur.pc);
                push!(u64::from(v as u32));
            }
            0x42 => {
                let v = leb_i64(cur.body, &mut cur.pc);
                push!(v as u64);
            }
            0x43 => {
                let b = cur.body.get(cur.pc..cur.pc + 4).unwrap_or(&[0; 4]);
                cur.pc += 4;
                push!(u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            }
            0x44 => {
                let b = cur.body.get(cur.pc..cur.pc + 8).unwrap_or(&[0; 8]);
                cur.pc += 8;
                push!(u64::from_le_bytes([
                    b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]
                ]));
            }

            0xfc => {
                let sub = leb_u32(cur.body, &mut cur.pc);
                match sub {
                    // trunc_sat: Rust's `as` saturates and maps NaN to 0, as the spec requires.
                    0 => {
                        let v = f32::from_bits(pop!() as u32);
                        push!(u64::from(v as i32 as u32));
                    }
                    1 => {
                        let v = f32::from_bits(pop!() as u32);
                        push!(u64::from(v as u32));
                    }
                    2 => {
                        let v = f64::from_bits(pop!());
                        push!(u64::from(v as i32 as u32));
                    }
                    3 => {
                        let v = f64::from_bits(pop!());
                        push!(u64::from(v as u32));
                    }
                    4 => {
                        let v = f32::from_bits(pop!() as u32);
                        push!(v as i64 as u64);
                    }
                    5 => {
                        let v = f32::from_bits(pop!() as u32);
                        push!(v as u64);
                    }
                    6 => {
                        let v = f64::from_bits(pop!());
                        push!(v as i64 as u64);
                    }
                    7 => {
                        let v = f64::from_bits(pop!());
                        push!(v as u64);
                    }
                    8 => {
                        // memory.init
                        let d = leb_u32(cur.body, &mut cur.pc) as usize;
                        cur.pc += 1; // 0x00
                        let n = pop!() as u32;
                        let src = pop!() as u32;
                        let dst = pop!() as u32;
                        memory_init(inst, d, dst, src, n)?;
                    }
                    9 => {
                        let d = leb_u32(cur.body, &mut cur.pc) as usize;
                        inst.dropped_data[d] = true;
                    }
                    10 => {
                        cur.pc += 2; // 0x00 0x00
                        let n = pop!() as u32;
                        let src = pop!() as u32;
                        let dst = pop!() as u32;
                        memory_copy(inst, dst, src, n)?;
                    }
                    11 => {
                        cur.pc += 1; // 0x00
                        let n = pop!() as u32;
                        let v = pop!() as u8;
                        let dst = pop!() as u32;
                        memory_fill(inst, dst, v, n)?;
                    }
                    _ => return Err(Error::Unsupported("unsupported 0xFC opcode")),
                }
            }

            _ => {
                numeric(op, &mut sp, stack)?;
            }
        }
    }

    *sp_out = sp;
    *cur_out = cur;
    Ok(())
}

/// Branches. Moves the carried values down, then jumps.
#[inline]
fn do_branch(
    cur: &mut Cursor<'_>,
    stack: &mut [u64],
    sp: &mut usize,
    target: u32,
    keep: u32,
    drop: u32,
) {
    let keep = keep as usize;
    let drop = drop as usize;
    if drop > 0 && keep > 0 {
        stack.copy_within(*sp - keep..*sp, *sp - keep - drop);
    }
    *sp -= drop;
    cur.pc = target as usize;
}

/// Cleanup on reaching the function's final `end`. Returns `true` when there is no caller.
fn finish_frame<'m>(
    inst: &Instance<'m, '_>,
    cur: &mut Cursor<'m>,
    stack: &mut [u64],
    sp: &mut usize,
    frames: &[Frame],
    nframes: &mut usize,
) -> bool {
    let n = cur.ret;
    stack.copy_within(*sp - n..*sp, cur.locals);
    *sp = cur.locals + n;
    finish_return(inst, cur, frames, nframes)
}

/// Pops one frame. Returns `true` when there is no caller.
fn finish_return<'m>(
    inst: &Instance<'m, '_>,
    cur: &mut Cursor<'m>,
    frames: &[Frame],
    nframes: &mut usize,
) -> bool {
    if *nframes == 0 {
        return true;
    }
    *nframes -= 1;
    let f = frames[*nframes];
    let defined = (f.func - inst.module.imported_funcs) as usize;
    cur.func = f.func;
    cur.pc = f.pc as usize;
    cur.locals = f.locals as usize;
    cur.ret = f.ret as usize;
    cur.body = inst.module.code[defined].body;
    cur.info = inst.validated.funcs[defined];
    false
}

/// Maximum number of host function arguments and results.
pub(crate) const MAX_HOST_ARITY: usize = 16;

/// Calls a function: a host function runs inline, a Wasm function pushes a frame.
#[allow(clippy::too_many_arguments)]
fn call<'m>(
    inst: &mut Instance<'m, '_>,
    resolver: &mut dyn Resolver,
    stack: &mut [u64],
    sp: &mut usize,
    frames: &mut [Frame],
    nframes: &mut usize,
    cur: &mut Cursor<'m>,
    f: u32,
    peak: &mut Peak,
) -> Result<()> {
    let ty = inst
        .module
        .func_type(f)
        .ok_or(Error::Invalid("unknown function"))?;
    let nparams = ty.param_count();
    let nresults = ty.result_count();

    if f < inst.module.imported_funcs {
        if nparams > MAX_HOST_ARITY || nresults > MAX_HOST_ARITY {
            return Err(Error::Unsupported("host function arity is too large"));
        }
        let mut args = [0u64; MAX_HOST_ARITY];
        let mut res = [0u64; MAX_HOST_ARITY];
        let base = *sp - nparams;
        args[..nparams].copy_from_slice(&stack[base..*sp]);
        let host = inst.host_funcs[f as usize];
        let mem: &mut [u8] = match inst.memory.as_mut() {
            Some(m) => m.bytes_mut(),
            None => &mut [],
        };
        resolver.call(host, &args[..nparams], &mut res[..nresults], mem)?;
        stack[base..base + nresults].copy_from_slice(&res[..nresults]);
        *sp = base + nresults;
        return Ok(());
    }

    if *nframes >= frames.len() {
        return Err(Error::Exhausted("call stack exhausted"));
    }
    frames[*nframes] = Frame {
        func: cur.func,
        pc: cur.pc as u32,
        locals: cur.locals as u32,
        ret: cur.ret as u32,
    };
    *nframes += 1;
    *cur = enter(inst, stack, sp, f, nparams, nresults, nframes, frames, peak)?;
    Ok(())
}

/// Numeric instructions. They touch only the top of the stack, never the instance.
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
pub(crate) fn numeric(op: u8, sp: &mut usize, stack: &mut [u64]) -> Result<()> {
    macro_rules! pop {
        () => {{
            *sp -= 1;
            stack[*sp]
        }};
    }
    macro_rules! push {
        ($v:expr) => {{
            stack[*sp] = $v;
            *sp += 1;
        }};
    }
    /// Binary operation on i32.
    macro_rules! i32_bin {
        (|$a:ident, $b:ident| $e:expr) => {{
            let $b = pop!() as u32;
            let $a = pop!() as u32;
            push!(u64::from($e));
        }};
    }
    macro_rules! i64_bin {
        (|$a:ident, $b:ident| $e:expr) => {{
            let $b = pop!();
            let $a = pop!();
            push!($e);
        }};
    }
    macro_rules! f32_bin {
        (|$a:ident, $b:ident| $e:expr) => {{
            let $b = f32::from_bits(pop!() as u32);
            let $a = f32::from_bits(pop!() as u32);
            let r: f32 = $e;
            push!(u64::from(r.to_bits()));
        }};
    }
    macro_rules! f64_bin {
        (|$a:ident, $b:ident| $e:expr) => {{
            let $b = f64::from_bits(pop!());
            let $a = f64::from_bits(pop!());
            let r: f64 = $e;
            push!(r.to_bits());
        }};
    }
    macro_rules! f32_un {
        (|$a:ident| $e:expr) => {{
            let $a = f32::from_bits(pop!() as u32);
            let r: f32 = $e;
            push!(u64::from(r.to_bits()));
        }};
    }
    macro_rules! f64_un {
        (|$a:ident| $e:expr) => {{
            let $a = f64::from_bits(pop!());
            let r: f64 = $e;
            push!(r.to_bits());
        }};
    }
    macro_rules! cmp {
        ($v:expr) => {{
            push!(u64::from(u32::from($v)));
        }};
    }

    match op {
        // --- i32 comparisons ---
        0x45 => {
            let a = pop!() as u32;
            cmp!(a == 0);
        }
        0x46 => {
            let b = pop!() as u32;
            let a = pop!() as u32;
            cmp!(a == b);
        }
        0x47 => {
            let b = pop!() as u32;
            let a = pop!() as u32;
            cmp!(a != b);
        }
        0x48 => {
            let b = pop!() as i32;
            let a = pop!() as i32;
            cmp!(a < b);
        }
        0x49 => {
            let b = pop!() as u32;
            let a = pop!() as u32;
            cmp!(a < b);
        }
        0x4a => {
            let b = pop!() as i32;
            let a = pop!() as i32;
            cmp!(a > b);
        }
        0x4b => {
            let b = pop!() as u32;
            let a = pop!() as u32;
            cmp!(a > b);
        }
        0x4c => {
            let b = pop!() as i32;
            let a = pop!() as i32;
            cmp!(a <= b);
        }
        0x4d => {
            let b = pop!() as u32;
            let a = pop!() as u32;
            cmp!(a <= b);
        }
        0x4e => {
            let b = pop!() as i32;
            let a = pop!() as i32;
            cmp!(a >= b);
        }
        0x4f => {
            let b = pop!() as u32;
            let a = pop!() as u32;
            cmp!(a >= b);
        }

        // --- i64 comparisons ---
        0x50 => {
            let a = pop!();
            cmp!(a == 0);
        }
        0x51 => {
            let b = pop!();
            let a = pop!();
            cmp!(a == b);
        }
        0x52 => {
            let b = pop!();
            let a = pop!();
            cmp!(a != b);
        }
        0x53 => {
            let b = pop!() as i64;
            let a = pop!() as i64;
            cmp!(a < b);
        }
        0x54 => {
            let b = pop!();
            let a = pop!();
            cmp!(a < b);
        }
        0x55 => {
            let b = pop!() as i64;
            let a = pop!() as i64;
            cmp!(a > b);
        }
        0x56 => {
            let b = pop!();
            let a = pop!();
            cmp!(a > b);
        }
        0x57 => {
            let b = pop!() as i64;
            let a = pop!() as i64;
            cmp!(a <= b);
        }
        0x58 => {
            let b = pop!();
            let a = pop!();
            cmp!(a <= b);
        }
        0x59 => {
            let b = pop!() as i64;
            let a = pop!() as i64;
            cmp!(a >= b);
        }
        0x5a => {
            let b = pop!();
            let a = pop!();
            cmp!(a >= b);
        }

        // --- f32 / f64 comparisons ---
        0x5b => {
            let b = f32::from_bits(pop!() as u32);
            let a = f32::from_bits(pop!() as u32);
            cmp!(a == b);
        }
        0x5c => {
            let b = f32::from_bits(pop!() as u32);
            let a = f32::from_bits(pop!() as u32);
            cmp!(a != b);
        }
        0x5d => {
            let b = f32::from_bits(pop!() as u32);
            let a = f32::from_bits(pop!() as u32);
            cmp!(a < b);
        }
        0x5e => {
            let b = f32::from_bits(pop!() as u32);
            let a = f32::from_bits(pop!() as u32);
            cmp!(a > b);
        }
        0x5f => {
            let b = f32::from_bits(pop!() as u32);
            let a = f32::from_bits(pop!() as u32);
            cmp!(a <= b);
        }
        0x60 => {
            let b = f32::from_bits(pop!() as u32);
            let a = f32::from_bits(pop!() as u32);
            cmp!(a >= b);
        }
        0x61 => {
            let b = f64::from_bits(pop!());
            let a = f64::from_bits(pop!());
            cmp!(a == b);
        }
        0x62 => {
            let b = f64::from_bits(pop!());
            let a = f64::from_bits(pop!());
            cmp!(a != b);
        }
        0x63 => {
            let b = f64::from_bits(pop!());
            let a = f64::from_bits(pop!());
            cmp!(a < b);
        }
        0x64 => {
            let b = f64::from_bits(pop!());
            let a = f64::from_bits(pop!());
            cmp!(a > b);
        }
        0x65 => {
            let b = f64::from_bits(pop!());
            let a = f64::from_bits(pop!());
            cmp!(a <= b);
        }
        0x66 => {
            let b = f64::from_bits(pop!());
            let a = f64::from_bits(pop!());
            cmp!(a >= b);
        }

        // --- i32 arithmetic ---
        0x67 => {
            let a = pop!() as u32;
            push!(u64::from(a.leading_zeros()));
        }
        0x68 => {
            let a = pop!() as u32;
            push!(u64::from(a.trailing_zeros()));
        }
        0x69 => {
            let a = pop!() as u32;
            push!(u64::from(a.count_ones()));
        }
        0x6a => i32_bin!(|a, b| a.wrapping_add(b)),
        0x6b => i32_bin!(|a, b| a.wrapping_sub(b)),
        0x6c => i32_bin!(|a, b| a.wrapping_mul(b)),
        0x6d => {
            let b = pop!() as i32;
            let a = pop!() as i32;
            if b == 0 {
                return Err(Error::Trap(Trap::IntegerDivideByZero));
            }
            if a == i32::MIN && b == -1 {
                return Err(Error::Trap(Trap::IntegerOverflow));
            }
            push!(u64::from(a.wrapping_div(b) as u32));
        }
        0x6e => {
            let b = pop!() as u32;
            let a = pop!() as u32;
            if b == 0 {
                return Err(Error::Trap(Trap::IntegerDivideByZero));
            }
            push!(u64::from(a / b));
        }
        0x6f => {
            let b = pop!() as i32;
            let a = pop!() as i32;
            if b == 0 {
                return Err(Error::Trap(Trap::IntegerDivideByZero));
            }
            push!(u64::from(a.wrapping_rem(b) as u32));
        }
        0x70 => {
            let b = pop!() as u32;
            let a = pop!() as u32;
            if b == 0 {
                return Err(Error::Trap(Trap::IntegerDivideByZero));
            }
            push!(u64::from(a % b));
        }
        0x71 => i32_bin!(|a, b| a & b),
        0x72 => i32_bin!(|a, b| a | b),
        0x73 => i32_bin!(|a, b| a ^ b),
        0x74 => i32_bin!(|a, b| a.wrapping_shl(b)),
        0x75 => {
            let b = pop!() as u32;
            let a = pop!() as i32;
            push!(u64::from(a.wrapping_shr(b) as u32));
        }
        0x76 => i32_bin!(|a, b| a.wrapping_shr(b)),
        0x77 => i32_bin!(|a, b| a.rotate_left(b % 32)),
        0x78 => i32_bin!(|a, b| a.rotate_right(b % 32)),

        // --- i64 arithmetic ---
        0x79 => {
            let a = pop!();
            push!(u64::from(a.leading_zeros()));
        }
        0x7a => {
            let a = pop!();
            push!(u64::from(a.trailing_zeros()));
        }
        0x7b => {
            let a = pop!();
            push!(u64::from(a.count_ones()));
        }
        0x7c => i64_bin!(|a, b| a.wrapping_add(b)),
        0x7d => i64_bin!(|a, b| a.wrapping_sub(b)),
        0x7e => i64_bin!(|a, b| a.wrapping_mul(b)),
        0x7f => {
            let b = pop!() as i64;
            let a = pop!() as i64;
            if b == 0 {
                return Err(Error::Trap(Trap::IntegerDivideByZero));
            }
            if a == i64::MIN && b == -1 {
                return Err(Error::Trap(Trap::IntegerOverflow));
            }
            push!(a.wrapping_div(b) as u64);
        }
        0x80 => {
            let b = pop!();
            let a = pop!();
            if b == 0 {
                return Err(Error::Trap(Trap::IntegerDivideByZero));
            }
            push!(a / b);
        }
        0x81 => {
            let b = pop!() as i64;
            let a = pop!() as i64;
            if b == 0 {
                return Err(Error::Trap(Trap::IntegerDivideByZero));
            }
            push!(a.wrapping_rem(b) as u64);
        }
        0x82 => {
            let b = pop!();
            let a = pop!();
            if b == 0 {
                return Err(Error::Trap(Trap::IntegerDivideByZero));
            }
            push!(a % b);
        }
        0x83 => i64_bin!(|a, b| a & b),
        0x84 => i64_bin!(|a, b| a | b),
        0x85 => i64_bin!(|a, b| a ^ b),
        0x86 => i64_bin!(|a, b| a.wrapping_shl(b as u32)),
        0x87 => {
            let b = pop!();
            let a = pop!() as i64;
            push!(a.wrapping_shr(b as u32) as u64);
        }
        0x88 => i64_bin!(|a, b| a.wrapping_shr(b as u32)),
        0x89 => i64_bin!(|a, b| a.rotate_left((b % 64) as u32)),
        0x8a => i64_bin!(|a, b| a.rotate_right((b % 64) as u32)),

        // --- f32 ---
        0x8b => f32_un!(|a| float::abs_f32(a)),
        0x8c => f32_un!(|a| float::neg_f32(a)),
        0x8d => f32_un!(|a| float::ceil_f32(a)),
        0x8e => f32_un!(|a| float::floor_f32(a)),
        0x8f => f32_un!(|a| float::trunc_f32(a)),
        0x90 => f32_un!(|a| float::nearest_f32(a)),
        0x91 => f32_un!(|a| float::sqrt_f32(a)),
        0x92 => f32_bin!(|a, b| a + b),
        0x93 => f32_bin!(|a, b| a - b),
        0x94 => f32_bin!(|a, b| a * b),
        0x95 => f32_bin!(|a, b| a / b),
        0x96 => f32_bin!(|a, b| float::min_f32(a, b)),
        0x97 => f32_bin!(|a, b| float::max_f32(a, b)),
        0x98 => f32_bin!(|a, b| float::copysign_f32(a, b)),

        // --- f64 ---
        0x99 => f64_un!(|a| float::abs_f64(a)),
        0x9a => f64_un!(|a| float::neg_f64(a)),
        0x9b => f64_un!(|a| float::ceil_f64(a)),
        0x9c => f64_un!(|a| float::floor_f64(a)),
        0x9d => f64_un!(|a| float::trunc_f64(a)),
        0x9e => f64_un!(|a| float::nearest_f64(a)),
        0x9f => f64_un!(|a| float::sqrt_f64(a)),
        0xa0 => f64_bin!(|a, b| a + b),
        0xa1 => f64_bin!(|a, b| a - b),
        0xa2 => f64_bin!(|a, b| a * b),
        0xa3 => f64_bin!(|a, b| a / b),
        0xa4 => f64_bin!(|a, b| float::min_f64(a, b)),
        0xa5 => f64_bin!(|a, b| float::max_f64(a, b)),
        0xa6 => f64_bin!(|a, b| float::copysign_f64(a, b)),

        // --- conversions ---
        0xa7 => {
            let a = pop!();
            push!(u64::from(a as u32));
        }
        0xa8 => {
            let a = f64::from(f32::from_bits(pop!() as u32));
            let t = trunc_check(a, -2_147_483_648.0, 2_147_483_648.0)?;
            push!(u64::from(t as i32 as u32));
        }
        0xa9 => {
            let a = f64::from(f32::from_bits(pop!() as u32));
            let t = trunc_check(a, 0.0, 4_294_967_296.0)?;
            push!(u64::from(t as u32));
        }
        0xaa => {
            let a = f64::from_bits(pop!());
            let t = trunc_check(a, -2_147_483_648.0, 2_147_483_648.0)?;
            push!(u64::from(t as i32 as u32));
        }
        0xab => {
            let a = f64::from_bits(pop!());
            let t = trunc_check(a, 0.0, 4_294_967_296.0)?;
            push!(u64::from(t as u32));
        }
        0xac => {
            let a = pop!() as u32;
            push!(i64::from(a as i32) as u64);
        }
        0xad => {
            let a = pop!() as u32;
            push!(u64::from(a));
        }
        0xae => {
            let a = f64::from(f32::from_bits(pop!() as u32));
            let t = trunc_check(a, -9_223_372_036_854_775_808.0, 9_223_372_036_854_775_808.0)?;
            push!(t as i64 as u64);
        }
        0xaf => {
            let a = f64::from(f32::from_bits(pop!() as u32));
            let t = trunc_check(a, 0.0, 18_446_744_073_709_551_616.0)?;
            push!(t as u64);
        }
        0xb0 => {
            let a = f64::from_bits(pop!());
            let t = trunc_check(a, -9_223_372_036_854_775_808.0, 9_223_372_036_854_775_808.0)?;
            push!(t as i64 as u64);
        }
        0xb1 => {
            let a = f64::from_bits(pop!());
            let t = trunc_check(a, 0.0, 18_446_744_073_709_551_616.0)?;
            push!(t as u64);
        }
        0xb2 => {
            let a = pop!() as u32 as i32;
            push!(u64::from((a as f32).to_bits()));
        }
        0xb3 => {
            let a = pop!() as u32;
            push!(u64::from((a as f32).to_bits()));
        }
        0xb4 => {
            let a = pop!() as i64;
            push!(u64::from((a as f32).to_bits()));
        }
        0xb5 => {
            let a = pop!();
            push!(u64::from((a as f32).to_bits()));
        }
        0xb6 => {
            let a = f64::from_bits(pop!());
            let r = if a.is_nan() {
                f32::from_bits(float::NAN_F32)
            } else {
                a as f32
            };
            push!(u64::from(r.to_bits()));
        }
        0xb7 => {
            let a = pop!() as u32 as i32;
            push!(f64::from(a).to_bits());
        }
        0xb8 => {
            let a = pop!() as u32;
            push!(f64::from(a).to_bits());
        }
        0xb9 => {
            let a = pop!() as i64;
            push!((a as f64).to_bits());
        }
        0xba => {
            let a = pop!();
            push!((a as f64).to_bits());
        }
        0xbb => {
            let a = f32::from_bits(pop!() as u32);
            let r = if a.is_nan() {
                f64::from_bits(float::NAN_F64)
            } else {
                f64::from(a)
            };
            push!(r.to_bits());
        }
        // reinterpret passes the bits through unchanged.
        0xbc..=0xbf => {}

        // --- sign-extension-ops ---
        0xc0 => {
            let a = pop!() as u32;
            push!(u64::from(i32::from(a as u8 as i8) as u32));
        }
        0xc1 => {
            let a = pop!() as u32;
            push!(u64::from(i32::from(a as u16 as i16) as u32));
        }
        0xc2 => {
            let a = pop!();
            push!(i64::from(a as u8 as i8) as u64);
        }
        0xc3 => {
            let a = pop!();
            push!(i64::from(a as u16 as i16) as u64);
        }
        0xc4 => {
            let a = pop!();
            push!(i64::from(a as u32 as i32) as u64);
        }

        _ => return Err(Error::Malformed("illegal opcode")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::span;

    #[test]
    fn a_span_that_would_wrap_in_32_bits_traps() {
        // On the 32-bit boards `usize` is 32 bits, where `0xffff_fff0 + 0x20`
        // is 0x10 and would pass a check of `at + n` against the length.
        assert!(span(0xffff_fff0, 0x20, 0x1_0000).is_err());
        assert!(span(u32::MAX, 1, 0x1_0000).is_err());
        assert_eq!(span(0xfff0, 0x10, 0x1_0000).ok(), Some(0xfff0..0x1_0000));
        assert_eq!(span(0x1_0000, 0, 0x1_0000).ok(), Some(0x1_0000..0x1_0000));
    }
}
