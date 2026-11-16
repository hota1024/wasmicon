//! Runs `Compiled` code. The call discipline is the interpreter's: an explicit
//! frame array instead of Rust recursion, the same depth and stack checks in
//! the same order, so `Exhausted` and `Peak` come out the same.

use super::{
    BR, BR_CMP, BR_CMP_IMM, BR_IF, BR_TABLE, BR_UNLESS, CALL, CALL_INDIRECT, CONST32, CONST64,
    COPY, Compiled, DATA_DROP, GLOBAL_GET, GLOBAL_SET, IMM, MEMORY_COPY, MEMORY_FILL, MEMORY_INIT,
    RETURN, SELECT, TRUNC_SAT, UNREACHABLE, numeric_arity,
};
use crate::error::{Error, Result, Trap};
use crate::instance::{Instance, NO_FUNC, Resolver};
use crate::interp::{Frame, MAX_HOST_ARITY, Peak, load_at, numeric, store_at};

/// Runs defined function `func`, whose `nparams` arguments are in
/// `stack[..nparams]`. The results end up in `stack[..nresults]`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn invoke(
    inst: &mut Instance<'_, '_>,
    jit: Compiled<'_>,
    resolver: &mut dyn Resolver,
    stack: &mut [u64],
    frames: &mut [Frame],
    peak: &mut Peak,
    func: u32,
    nparams: usize,
) -> Result<()> {
    let mut nframes = 0usize;
    let ip = enter(
        inst,
        jit,
        stack,
        0,
        func,
        nparams,
        nframes,
        frames.len(),
        peak,
    )?;
    run(inst, jit, resolver, stack, frames, &mut nframes, ip, peak)
}

/// Sets up the frame of defined function `func` at `fp`, whose arguments are
/// already there, and returns its first instruction. Mirrors `interp::enter`.
#[allow(clippy::too_many_arguments)]
fn enter(
    inst: &Instance<'_, '_>,
    jit: Compiled<'_>,
    stack: &mut [u64],
    fp: usize,
    func: u32,
    nparams: usize,
    nframes: usize,
    max_frames: usize,
    peak: &mut Peak,
) -> Result<usize> {
    if nframes >= max_frames {
        return Err(Error::Exhausted("call stack exhausted"));
    }
    let defined = (func - inst.module.imported_funcs) as usize;
    let info = *inst
        .validated
        .funcs
        .get(defined)
        .ok_or(Error::Invalid("unknown function"))?;
    let entry = *jit
        .entry
        .get(defined)
        .ok_or(Error::Invalid("unknown function"))?;
    let slots = info.frame_slots as usize;
    let reserved = fp + slots + info.max_stack as usize;
    peak.call_depth = peak.call_depth.max(nframes as u32 + 1);
    peak.operand_slots = peak.operand_slots.max(reserved as u32);
    if reserved > stack.len() {
        return Err(Error::Exhausted("operand stack overflow"));
    }
    stack[fp + nparams..fp + slots].fill(0);
    Ok(entry as usize)
}

// Names for the `IMM` and `BR_CMP` forms the executor matches on.
const ADDI: u16 = IMM + 0x6a;
const SUBI: u16 = IMM + 0x6b;
const MULI: u16 = IMM + 0x6c;
const ANDI: u16 = IMM + 0x71;
const ORI: u16 = IMM + 0x72;
const XORI: u16 = IMM + 0x73;
const SHLI: u16 = IMM + 0x74;
const SHRSI: u16 = IMM + 0x75;
const SHRUI: u16 = IMM + 0x76;
const EQI: u16 = IMM + 0x46;
const NEI: u16 = IMM + 0x47;
const LTSI: u16 = IMM + 0x48;
const LTUI: u16 = IMM + 0x49;
const GTSI: u16 = IMM + 0x4a;
const GTUI: u16 = IMM + 0x4b;
const LESI: u16 = IMM + 0x4c;
const LEUI: u16 = IMM + 0x4d;
const GESI: u16 = IMM + 0x4e;
const GEUI: u16 = IMM + 0x4f;
const BEQ: u16 = BR_CMP + 0x46;
const BNE: u16 = BR_CMP + 0x47;
const BLTS: u16 = BR_CMP + 0x48;
const BLTU: u16 = BR_CMP + 0x49;
const BGTS: u16 = BR_CMP + 0x4a;
const BGTU: u16 = BR_CMP + 0x4b;
const BLES: u16 = BR_CMP + 0x4c;
const BLEU: u16 = BR_CMP + 0x4d;
const BGES: u16 = BR_CMP + 0x4e;
const BGEU: u16 = BR_CMP + 0x4f;
const BEQI: u16 = BR_CMP_IMM + 0x46;
const BNEI: u16 = BR_CMP_IMM + 0x47;
const BLTSI: u16 = BR_CMP_IMM + 0x48;
const BLTUI: u16 = BR_CMP_IMM + 0x49;
const BGTSI: u16 = BR_CMP_IMM + 0x4a;
const BGTUI: u16 = BR_CMP_IMM + 0x4b;
const BLESI: u16 = BR_CMP_IMM + 0x4c;
const BLEUI: u16 = BR_CMP_IMM + 0x4d;
const BGESI: u16 = BR_CMP_IMM + 0x4e;
const BGEUI: u16 = BR_CMP_IMM + 0x4f;

// `match_overlapping_arm`: the hot numeric opcodes have their own arms
// before the catch-all range that hands the rest to `interp::numeric`.
#[allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    clippy::too_many_arguments,
    clippy::match_overlapping_arm
)]
fn run(
    inst: &mut Instance<'_, '_>,
    jit: Compiled<'_>,
    resolver: &mut dyn Resolver,
    stack: &mut [u64],
    frames: &mut [Frame],
    nframes: &mut usize,
    mut ip: usize,
    peak: &mut Peak,
) -> Result<()> {
    let code = jit.code;
    let mut fp = 0usize;

    loop {
        let w = code[ip];
        let op = (w & 0xffff) as u16;
        let x = (w >> 16) as usize;

        macro_rules! s {
            ($i:expr) => {
                stack[fp + $i as usize]
            };
        }
        macro_rules! w {
            ($k:expr) => {
                code[ip + $k]
            };
        }
        macro_rules! lo {
            ($k:expr) => {
                (code[ip + $k] & 0xffff) as usize
            };
        }
        macro_rules! hi {
            ($k:expr) => {
                (code[ip + $k] >> 16) as usize
            };
        }
        macro_rules! mem {
            () => {
                inst.memory
                    .as_mut()
                    .ok_or(Error::Invalid("unknown memory"))?
            };
        }
        // i32 binary operation: `[op|d] [a|b]`.
        macro_rules! i32_bin {
            (|$a:ident, $b:ident| $e:expr) => {{
                let $a = s!(lo!(1)) as u32;
                let $b = s!(hi!(1)) as u32;
                s!(x) = u64::from($e);
                ip += 2;
            }};
        }
        // The same with a constant right operand: `[op|d] [a] [imm]`.
        macro_rules! i32_imm {
            (|$a:ident, $b:ident| $e:expr) => {{
                let $a = s!(w!(1)) as u32;
                let $b = w!(2);
                s!(x) = u64::from($e);
                ip += 3;
            }};
        }
        // Compare and jump: `[op|a] [b] [target]`, `b` a slot or a constant.
        macro_rules! br_cmp {
            ($b:expr, |$l:ident, $r:ident| $e:expr) => {{
                let $l = s!(x) as u32;
                let $r = $b;
                if $e {
                    ip = w!(2) as usize;
                } else {
                    ip += 3;
                }
            }};
        }
        macro_rules! i64_bin {
            (|$a:ident, $b:ident| $e:expr) => {{
                let $a = s!(lo!(1));
                let $b = s!(hi!(1));
                s!(x) = $e;
                ip += 2;
            }};
        }
        macro_rules! load {
            ($n:expr, |$b:ident| $e:expr) => {{
                let a = s!(w!(1)) as u32;
                let $b = load_at(mem!(), a, w!(2), $n)?;
                s!(x) = $e;
                ip += 3;
            }};
        }
        macro_rules! store {
            ($v:expr) => {{
                let a = s!(w!(1)) as u32;
                let o = w!(2);
                let v = s!(x);
                store_at(mem!(), a, o, &$v(v))?;
                ip += 3;
            }};
        }

        match op {
            COPY => {
                s!(x) = s!(w!(1));
                ip += 2;
            }
            BR => ip = w!(1) as usize,
            BR_IF => {
                if s!(x) as u32 != 0 {
                    ip = w!(1) as usize;
                } else {
                    ip += 2;
                }
            }
            BR_UNLESS => {
                if s!(x) as u32 == 0 {
                    ip = w!(1) as usize;
                } else {
                    ip += 2;
                }
            }
            CONST32 => {
                s!(x) = u64::from(w!(1));
                ip += 2;
            }
            CONST64 => {
                s!(x) = u64::from(w!(1)) | u64::from(w!(2)) << 32;
                ip += 3;
            }

            // --- hot integer instructions; the rest go through `numeric` ---
            0x45 => {
                s!(x) = u64::from(s!(w!(1)) as u32 == 0);
                ip += 2;
            }
            0x46 => i32_bin!(|a, b| a == b),
            0x47 => i32_bin!(|a, b| a != b),
            0x48 => i32_bin!(|a, b| (a as i32) < (b as i32)),
            0x49 => i32_bin!(|a, b| a < b),
            0x4a => i32_bin!(|a, b| (a as i32) > (b as i32)),
            0x4b => i32_bin!(|a, b| a > b),
            0x4c => i32_bin!(|a, b| (a as i32) <= (b as i32)),
            0x4d => i32_bin!(|a, b| a <= b),
            0x4e => i32_bin!(|a, b| (a as i32) >= (b as i32)),
            0x4f => i32_bin!(|a, b| a >= b),
            0x6a => i32_bin!(|a, b| a.wrapping_add(b)),
            0x6b => i32_bin!(|a, b| a.wrapping_sub(b)),
            0x6c => i32_bin!(|a, b| a.wrapping_mul(b)),
            0x71 => i32_bin!(|a, b| a & b),
            0x72 => i32_bin!(|a, b| a | b),
            0x73 => i32_bin!(|a, b| a ^ b),
            0x74 => i32_bin!(|a, b| a.wrapping_shl(b)),
            0x75 => i32_bin!(|a, b| (a as i32).wrapping_shr(b) as u32),
            0x76 => i32_bin!(|a, b| a.wrapping_shr(b)),
            ADDI => i32_imm!(|a, b| a.wrapping_add(b)),
            SUBI => i32_imm!(|a, b| a.wrapping_sub(b)),
            MULI => i32_imm!(|a, b| a.wrapping_mul(b)),
            ANDI => i32_imm!(|a, b| a & b),
            ORI => i32_imm!(|a, b| a | b),
            XORI => i32_imm!(|a, b| a ^ b),
            SHLI => i32_imm!(|a, b| a.wrapping_shl(b)),
            SHRSI => i32_imm!(|a, b| (a as i32).wrapping_shr(b) as u32),
            SHRUI => i32_imm!(|a, b| a.wrapping_shr(b)),
            EQI => i32_imm!(|a, b| a == b),
            NEI => i32_imm!(|a, b| a != b),
            LTSI => i32_imm!(|a, b| (a as i32) < (b as i32)),
            LTUI => i32_imm!(|a, b| a < b),
            GTSI => i32_imm!(|a, b| (a as i32) > (b as i32)),
            GTUI => i32_imm!(|a, b| a > b),
            LESI => i32_imm!(|a, b| (a as i32) <= (b as i32)),
            LEUI => i32_imm!(|a, b| a <= b),
            GESI => i32_imm!(|a, b| (a as i32) >= (b as i32)),
            GEUI => i32_imm!(|a, b| a >= b),

            BEQ => br_cmp!(s!(w!(1)) as u32, |a, b| a == b),
            BNE => br_cmp!(s!(w!(1)) as u32, |a, b| a != b),
            BLTS => br_cmp!(s!(w!(1)) as u32, |a, b| (a as i32) < (b as i32)),
            BLTU => br_cmp!(s!(w!(1)) as u32, |a, b| a < b),
            BGTS => br_cmp!(s!(w!(1)) as u32, |a, b| (a as i32) > (b as i32)),
            BGTU => br_cmp!(s!(w!(1)) as u32, |a, b| a > b),
            BLES => br_cmp!(s!(w!(1)) as u32, |a, b| (a as i32) <= (b as i32)),
            BLEU => br_cmp!(s!(w!(1)) as u32, |a, b| a <= b),
            BGES => br_cmp!(s!(w!(1)) as u32, |a, b| (a as i32) >= (b as i32)),
            BGEU => br_cmp!(s!(w!(1)) as u32, |a, b| a >= b),

            BEQI => br_cmp!(w!(1), |a, b| a == b),
            BNEI => br_cmp!(w!(1), |a, b| a != b),
            BLTSI => br_cmp!(w!(1), |a, b| (a as i32) < (b as i32)),
            BLTUI => br_cmp!(w!(1), |a, b| a < b),
            BGTSI => br_cmp!(w!(1), |a, b| (a as i32) > (b as i32)),
            BGTUI => br_cmp!(w!(1), |a, b| a > b),
            BLESI => br_cmp!(w!(1), |a, b| (a as i32) <= (b as i32)),
            BLEUI => br_cmp!(w!(1), |a, b| a <= b),
            BGESI => br_cmp!(w!(1), |a, b| (a as i32) >= (b as i32)),
            BGEUI => br_cmp!(w!(1), |a, b| a >= b),

            0x7c => i64_bin!(|a, b| a.wrapping_add(b)),
            0x7d => i64_bin!(|a, b| a.wrapping_sub(b)),
            0x83 => i64_bin!(|a, b| a & b),
            0x84 => i64_bin!(|a, b| a | b),
            0x85 => i64_bin!(|a, b| a ^ b),
            0xa7 => {
                s!(x) = u64::from(s!(w!(1)) as u32);
                ip += 2;
            }

            // --- loads and stores ---
            0x28 | 0x2a | 0x35 => {
                load!(4, |b| u64::from(u32::from_le_bytes([
                    b[0], b[1], b[2], b[3]
                ])));
            }
            0x29 | 0x2b => load!(8, |b| u64::from_le_bytes([
                b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]
            ])),
            0x2c => load!(1, |b| u64::from(i32::from(b[0] as i8) as u32)),
            0x2d | 0x31 => load!(1, |b| u64::from(b[0])),
            0x2e => load!(2, |b| u64::from(
                i32::from(i16::from_le_bytes([b[0], b[1]])) as u32
            )),
            0x2f | 0x33 => load!(2, |b| u64::from(u16::from_le_bytes([b[0], b[1]]))),
            0x30 => load!(1, |b| i64::from(b[0] as i8) as u64),
            0x32 => load!(2, |b| i64::from(i16::from_le_bytes([b[0], b[1]])) as u64),
            0x34 => load!(
                4,
                |b| i64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])) as u64
            ),
            0x36 | 0x38 | 0x3e => store!(|v: u64| (v as u32).to_le_bytes()),
            0x37 | 0x39 => store!(|v: u64| v.to_le_bytes()),
            0x3a | 0x3c => store!(|v: u64| [v as u8]),
            0x3b | 0x3d => store!(|v: u64| (v as u16).to_le_bytes()),
            0x3f => {
                s!(x) = u64::from(mem!().pages());
                ip += 1;
            }
            0x40 => {
                let d = s!(w!(1)) as u32;
                // -1 on failure (docs/abi-spec.md §6.2).
                s!(x) = u64::from(mem!().grow(d).unwrap_or(-1i32 as u32));
                ip += 2;
            }

            0x45..=0xc4 => {
                let op = op as u8;
                if numeric_arity(op) == 1 {
                    let mut t = [s!(w!(1))];
                    let mut sp = 1;
                    numeric(op, &mut sp, &mut t)?;
                    s!(x) = t[0];
                } else {
                    let mut t = [s!(lo!(1)), s!(hi!(1))];
                    let mut sp = 2;
                    numeric(op, &mut sp, &mut t)?;
                    s!(x) = t[0];
                }
                ip += 2;
            }

            SELECT => {
                let c = s!(w!(2)) as u32;
                s!(x) = if c != 0 { s!(lo!(1)) } else { s!(hi!(1)) };
                ip += 3;
            }
            GLOBAL_GET => {
                s!(x) = inst.globals[w!(1) as usize];
                ip += 2;
            }
            GLOBAL_SET => {
                inst.globals[w!(1) as usize] = s!(x);
                ip += 2;
            }

            BR_TABLE => {
                let n = w!(1);
                let i = s!(x) as u32;
                let k = if i < n { i } else { n };
                ip = w!(2 + k as usize) as usize;
            }
            RETURN => {
                let src = fp + w!(1) as usize;
                stack.copy_within(src..src + x, fp);
                if *nframes == 0 {
                    return Ok(());
                }
                *nframes -= 1;
                let f = frames[*nframes];
                fp = f.locals as usize;
                ip = f.pc as usize;
            }
            CALL | CALL_INDIRECT => {
                let f = if op == CALL {
                    w!(1)
                } else {
                    let t = w!(1);
                    let i = s!(w!(2)) as u32;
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
                    slot
                };
                let next = ip + if op == CALL { 2 } else { 3 };
                let ty = inst
                    .module
                    .func_type(f)
                    .ok_or(Error::Invalid("unknown function"))?;
                let nparams = ty.param_count();
                let nresults = ty.result_count();
                let base = fp + x;

                if f < inst.module.imported_funcs {
                    if nparams > MAX_HOST_ARITY || nresults > MAX_HOST_ARITY {
                        return Err(Error::Unsupported("host function arity is too large"));
                    }
                    let mut args = [0u64; MAX_HOST_ARITY];
                    let mut res = [0u64; MAX_HOST_ARITY];
                    args[..nparams].copy_from_slice(&stack[base..base + nparams]);
                    let host = inst.host_funcs[f as usize];
                    let mem: &mut [u8] = match inst.memory.as_mut() {
                        Some(m) => m.bytes_mut(),
                        None => &mut [],
                    };
                    resolver.call(host, &args[..nparams], &mut res[..nresults], mem)?;
                    stack[base..base + nresults].copy_from_slice(&res[..nresults]);
                    ip = next;
                    continue;
                }

                if *nframes >= frames.len() {
                    return Err(Error::Exhausted("call stack exhausted"));
                }
                frames[*nframes] = Frame {
                    func: f,
                    pc: next as u32,
                    locals: fp as u32,
                    ret: 0,
                };
                *nframes += 1;
                ip = enter(
                    inst,
                    jit,
                    stack,
                    base,
                    f,
                    nparams,
                    *nframes,
                    frames.len(),
                    peak,
                )?;
                fp = base;
            }

            UNREACHABLE => return Err(Error::Trap(Trap::Unreachable)),

            _ if (TRUNC_SAT..TRUNC_SAT + 8).contains(&op) => {
                let a = s!(w!(1));
                // `numeric` has no 0xFC prefix. Rust's `as` saturates and maps
                // NaN to 0, as the spec requires (the same as `interp::run`).
                s!(x) = match op - TRUNC_SAT {
                    0 => u64::from(f32::from_bits(a as u32) as i32 as u32),
                    1 => u64::from(f32::from_bits(a as u32) as u32),
                    2 => u64::from(f64::from_bits(a) as i32 as u32),
                    3 => u64::from(f64::from_bits(a) as u32),
                    4 => f32::from_bits(a as u32) as i64 as u64,
                    5 => f32::from_bits(a as u32) as u64,
                    6 => f64::from_bits(a) as i64 as u64,
                    _ => f64::from_bits(a) as u64,
                };
                ip += 2;
            }

            MEMORY_INIT => {
                let d = w!(1) as usize;
                let n = s!(x) as u32 as usize;
                let dst = s!(lo!(2)) as u32 as usize;
                let src = s!(hi!(2)) as u32 as usize;
                let seg = if inst.dropped_data[d] {
                    &[][..]
                } else {
                    inst.module.datas[d].bytes
                };
                if src + n > seg.len() {
                    return Err(Error::Trap(Trap::MemoryOutOfBounds));
                }
                let m = mem!();
                if dst + n > m.len() {
                    return Err(Error::Trap(Trap::MemoryOutOfBounds));
                }
                m.bytes_mut()[dst..dst + n].copy_from_slice(&seg[src..src + n]);
                ip += 3;
            }
            DATA_DROP => {
                inst.dropped_data[w!(1) as usize] = true;
                ip += 2;
            }
            MEMORY_COPY => {
                let n = s!(x) as u32 as usize;
                let dst = s!(lo!(1)) as u32 as usize;
                let src = s!(hi!(1)) as u32 as usize;
                let m = mem!();
                if src + n > m.len() || dst + n > m.len() {
                    return Err(Error::Trap(Trap::MemoryOutOfBounds));
                }
                m.bytes_mut().copy_within(src..src + n, dst);
                ip += 2;
            }
            MEMORY_FILL => {
                let n = s!(x) as u32 as usize;
                let dst = s!(lo!(1)) as u32 as usize;
                let v = s!(hi!(1)) as u8;
                let m = mem!();
                if dst + n > m.len() {
                    return Err(Error::Trap(Trap::MemoryOutOfBounds));
                }
                m.bytes_mut()[dst..dst + n].fill(v);
                ip += 2;
            }

            _ => return Err(Error::Invalid("JIT: bad operation")),
        }
    }
}
