//! Bytecode to `Compiled`. Runs after validation, so the input is well formed
//! and well typed; this pass only tracks stack heights, not types.
//!
//! The stack is virtual: each height records the slot that holds its value.
//! That is the height's own slot once materialized, a local's slot after a
//! `local.get`, or `KONST` after a constant (both lazy). A lazy value turns
//! into a copy or a constant load only when needed: before its local is
//! written, at a block boundary, as a call argument, or as an operand that
//! has no immediate form. Every
//! block entry materializes the whole stack, so at any label the values below
//! the block are in their own slots whichever path reached it.
//!
//! The output is written in two passes over the same code: the first counts
//! the words, the arena hands out exactly that much, the second writes them.
//! Nothing a pass decides depends on what it wrote, so both see the same
//! lengths.

use super::{
    BR, BR_CMP, BR_CMP_IMM, BR_IF, BR_TABLE, BR_UNLESS, CALL, CALL_INDIRECT, CONST32, CONST64,
    COPY, Compiled, DATA_DROP, GLOBAL_GET, GLOBAL_SET, IMM, MEMORY_COPY, MEMORY_FILL, MEMORY_INIT,
    RETURN, SELECT, TRUNC_SAT, UNREACHABLE, has_imm, negate, numeric_arity,
};
use crate::arena::Arena;
use crate::error::{Error, Result};
use crate::interp::{leb_i32, leb_i64, leb_u32, memarg, skip_block_type};
use crate::module::Module;
use crate::validate::Validated;

/// Compiles every defined function of a validated module.
///
/// The code goes in `arena`; `scratch` holds the working stacks, about
/// 10 B per operand of the deepest function and 28 B per control level, and
/// is free again when this returns (`Arena::scope`). Fails with
/// `Unsupported` when a frame needs more than 65,535 slots (beyond the
/// default `Config` limits; the last 16-bit value is `KONST`) and with
/// `OutOfArena` when the code does not fit `arena` or the stacks `scratch`.
pub fn compile<'a>(
    m: &Module<'_, '_>,
    v: &Validated<'_>,
    arena: &mut Arena<'a>,
    scratch: &mut Arena<'_>,
) -> Result<Compiled<'a>> {
    scratch.scope(|s| compile_in(m, v, arena, s))
}

fn compile_in<'a>(
    m: &Module<'_, '_>,
    v: &Validated<'_>,
    arena: &mut Arena<'a>,
    scratch: &mut Arena<'_>,
) -> Result<Compiled<'a>> {
    let mut max_stack = 0usize;
    for info in v.funcs {
        let slots = info.frame_slots as usize + info.max_stack as usize;
        if slots > usize::from(KONST) {
            return Err(Error::Unsupported("JIT frame over 65535 slots"));
        }
        max_stack = max_stack.max(info.max_stack as usize);
    }
    let vs = scratch.alloc(max_stack, 0u16)?;
    let kv = scratch.alloc(max_stack, 0u64)?;
    let ctl = scratch.alloc(v.max_control as usize + 1, Ctl::default())?;

    let entry = arena.alloc(m.code.len(), 0u32)?;
    let mut count = Out { buf: None, len: 0 };
    for i in 0..m.code.len() {
        func(m, v, i, &mut count, vs, kv, ctl)?;
    }
    let code = arena.alloc(count.len, 0u32)?;
    let mut out = Out {
        buf: Some(code),
        len: 0,
    };
    for (i, e) in entry.iter_mut().enumerate() {
        *e = out.len as u32;
        func(m, v, i, &mut out, vs, kv, ctl)?;
    }
    let code = out.buf.unwrap_or_default();
    if out.len != code.len() {
        return Err(Error::Invalid("JIT passes disagree"));
    }
    Ok(Compiled { code, entry })
}

/// The output, or only its length during the counting pass.
struct Out<'b> {
    buf: Option<&'b mut [u32]>,
    len: usize,
}

impl Out<'_> {
    fn word(&mut self, w: u32) {
        if let Some(b) = self.buf.as_deref_mut()
            && let Some(slot) = b.get_mut(self.len)
        {
            *slot = w;
        }
        self.len += 1;
    }

    fn head(&mut self, op: u16, x: u16) {
        self.word(u32::from(op) | u32::from(x) << 16);
    }

    fn pair(&mut self, a: u16, b: u16) {
        self.word(u32::from(a) | u32::from(b) << 16);
    }

    /// Rewrites the slot in the first word of the instruction at `pos`.
    fn patch_x(&mut self, pos: usize, x: u16) {
        if let Some(w) = self.buf.as_deref_mut().and_then(|b| b.get_mut(pos)) {
            *w = (*w & 0xffff) | u32::from(x) << 16;
        }
    }

    /// Emits a branch target word not yet known, chained to `*head`.
    ///
    /// The word holds the previous link (position + 1, 0 ends the chain)
    /// until `resolve` overwrites every link with the target.
    fn forward(&mut self, head: &mut u32) {
        let pos = self.len as u32;
        self.word(*head);
        *head = pos + 1;
    }

    fn resolve(&mut self, head: u32, target: u32) {
        let Some(b) = self.buf.as_deref_mut() else {
            return;
        };
        let mut link = head;
        while link != 0 {
            let Some(w) = b.get_mut(link as usize - 1) else {
                return;
            };
            link = *w;
            *w = target;
        }
    }

    /// Drops everything from `pos` on, to emit it again in another form.
    fn truncate(&mut self, pos: usize) {
        self.len = pos;
    }

    fn set(&mut self, pos: usize, w: u32) {
        if let Some(slot) = self.buf.as_deref_mut().and_then(|b| b.get_mut(pos)) {
            *slot = w;
        }
    }
}

/// The virtual stack entry of a constant not yet loaded; the value is in `kv`.
const KONST: u16 = u16::MAX;

/// The last instruction emitted, when it wrote its result to a fresh operand
/// slot that nothing has read yet. `local.set` can then retarget it instead
/// of copying, and a conditional branch can absorb a comparison.
#[derive(Clone, Copy)]
struct Last {
    pos: usize,
    /// The result slot.
    d: u16,
    op: u16,
    /// The first operand slot (numeric instructions only).
    a: u16,
    /// The second operand slot, or the immediate of an `IMM` form.
    b: u32,
}

const BLOCK: u8 = 0;
const LOOP: u8 = 1;
const IF: u8 = 2;
const FUNC: u8 = 3;

/// One open block.
#[derive(Clone, Copy, Default)]
struct Ctl {
    kind: u8,
    /// Stack height below the block's parameters.
    height: u32,
    params: u32,
    results: u32,
    /// `LOOP`: where the loop starts.
    start: u32,
    /// Forward branches to the block's end (an `Out::forward` chain).
    fixups: u32,
    /// `IF` before its `else`: the jump over the `then` arm.
    else_fixup: u32,
}

/// The state of one function's compilation.
struct Fn<'x, 'b, 'm> {
    m: &'x Module<'m, 'x>,
    out: &'x mut Out<'b>,
    /// Slot holding each height's value, or `KONST`.
    vs: &'x mut [u16],
    /// The value of each `KONST` height.
    kv: &'x mut [u64],
    h: usize,
    ctl: &'x mut [Ctl],
    nctl: usize,
    /// Parameters plus locals: the first operand slot.
    fs: usize,
    last: Option<Last>,
    /// Code after `br`, `br_table`, `return` or `unreachable`, up to the end of
    /// the block, is not emitted.
    dead: bool,
    /// Blocks opened inside dead code.
    dead_depth: u32,
}

fn func(
    m: &Module<'_, '_>,
    v: &Validated<'_>,
    i: usize,
    out: &mut Out<'_>,
    vs: &mut [u16],
    kv: &mut [u64],
    ctl: &mut [Ctl],
) -> Result<()> {
    let info = v.funcs[i];
    let body = m.code[i].body;
    let ty = m
        .func_type(m.imported_funcs + i as u32)
        .ok_or(Error::Invalid("unknown function"))?;
    let mut f = Fn {
        m,
        out,
        vs,
        kv,
        h: 0,
        ctl,
        nctl: 1,
        fs: info.frame_slots as usize,
        last: None,
        dead: false,
        dead_depth: 0,
    };
    f.ctl[0] = Ctl {
        kind: FUNC,
        results: ty.result_count() as u32,
        ..Ctl::default()
    };
    let mut pc = 0usize;
    while f.nctl > 0 {
        let op = *body.get(pc).ok_or(Error::Invalid("JIT ran off the body"))?;
        pc += 1;
        if f.dead {
            f.skip(op, body, &mut pc)?;
        } else {
            f.op(op, body, &mut pc)?;
        }
    }
    Ok(())
}

impl Fn<'_, '_, '_> {
    fn temp(&self, h: usize) -> u16 {
        // `compile` checked that frame_slots + max_stack fits in 16 bits.
        (self.fs + h) as u16
    }

    /// Pops a value as a slot, loading a constant into its own slot first.
    fn pop(&mut self) -> u16 {
        self.h -= 1;
        if self.vs[self.h] == KONST {
            let d = self.temp(self.h);
            self.load(d, self.h);
            self.vs[self.h] = d;
        }
        self.vs[self.h]
    }

    /// Writes height `h`'s value to slot `d`.
    fn load(&mut self, d: u16, h: usize) {
        self.last = None;
        if self.vs[h] == KONST {
            let v = self.kv[h];
            if v >> 32 == 0 {
                self.out.head(CONST32, d);
                self.out.word(v as u32);
            } else {
                self.out.head(CONST64, d);
                self.out.word(v as u32);
                self.out.word((v >> 32) as u32);
            }
        } else if self.vs[h] != d {
            self.out.head(COPY, d);
            self.out.word(u32::from(self.vs[h]));
        }
    }

    /// Pushes a constant (as `u64` slot bits) without emitting anything.
    fn konst(&mut self, v: u64) {
        self.vs[self.h] = KONST;
        self.kv[self.h] = v;
        self.h += 1;
    }

    /// Pushes a fresh operand slot and returns it.
    fn push(&mut self) -> u16 {
        let s = self.temp(self.h);
        self.vs[self.h] = s;
        self.h += 1;
        s
    }

    /// Materializes heights `from..to`.
    fn flush(&mut self, from: usize, to: usize) {
        for h in from..to {
            let d = self.temp(h);
            if self.vs[h] != d {
                self.load(d, h);
                self.vs[h] = d;
            }
        }
    }

    /// Materializes the lazy reads of local `x` below height `to`, before `x` is written.
    fn flush_local(&mut self, x: u16, to: usize) {
        for h in 0..to {
            if self.vs[h] == x {
                let d = self.temp(h);
                self.out.head(COPY, d);
                self.out.word(u32::from(x));
                self.vs[h] = d;
                self.last = None;
            }
        }
    }

    fn reads_local(&self, x: u16, to: usize) -> bool {
        self.vs[..to].contains(&x)
    }

    /// An instruction whose result is the fresh slot `d`, starting at `pos`.
    fn result_at(&mut self, pos: usize, d: u16) {
        self.last = Some(Last {
            pos,
            d,
            op: 0,
            a: 0,
            b: 0,
        });
    }

    /// Emits the head of a jump taken when `cond` is (`when`) or is not 0;
    /// the caller adds the target word. A comparison emitted just before,
    /// whose result is `cond`, is folded into the jump.
    fn cond_jump(&mut self, cond: u16, when: bool) {
        let last = self.last.take();
        if let Some(l) = last
            && l.d == cond
        {
            let op = l.op;
            if op == 0x45 {
                self.out.truncate(l.pos);
                self.out.head(if when { BR_UNLESS } else { BR_IF }, l.a);
                return;
            }
            let (base, cmp) = if (0x46..=0x4f).contains(&op) {
                (BR_CMP, op as u8)
            } else if (IMM + 0x46..=IMM + 0x4f).contains(&op) {
                (BR_CMP_IMM, (op - IMM) as u8)
            } else {
                (0, 0)
            };
            if base != 0 {
                let cmp = if when { cmp } else { negate(cmp) };
                self.out.truncate(l.pos);
                self.out.head(base + u16::from(cmp), l.a);
                self.out.word(l.b);
                return;
            }
        }
        self.out.head(if when { BR_IF } else { BR_UNLESS }, cond);
    }

    fn block_type(&self, body: &[u8], pc: &mut usize) -> Result<(u32, u32)> {
        let b = *body.get(*pc).unwrap_or(&0);
        if b == 0x40 {
            *pc += 1;
            return Ok((0, 0));
        }
        if (0x7c..=0x7f).contains(&b) {
            *pc += 1;
            return Ok((0, 1));
        }
        let t = leb_i64(body, pc);
        let ty = self
            .m
            .types
            .get(t as usize)
            .ok_or(Error::Invalid("unknown type"))?;
        Ok((ty.param_count() as u32, ty.result_count() as u32))
    }

    fn open(&mut self, kind: u8, params: u32, results: u32) {
        self.flush(0, self.h);
        self.last = None;
        self.ctl[self.nctl] = Ctl {
            kind,
            height: (self.h - params as usize) as u32,
            params,
            results,
            start: self.out.len as u32,
            fixups: 0,
            else_fixup: 0,
        };
        self.nctl += 1;
    }

    fn label(&self, depth: u32) -> Ctl {
        self.ctl[self.nctl - 1 - depth as usize]
    }

    /// How many values a branch to `c` carries.
    fn arity(c: &Ctl) -> usize {
        if c.kind == LOOP {
            c.params as usize
        } else {
            c.results as usize
        }
    }

    /// Whether a branch to `c` needs copies or a return before the jump.
    fn needs_moves(&self, c: &Ctl) -> bool {
        if c.kind == FUNC {
            return true;
        }
        let keep = Self::arity(c);
        (0..keep).any(|i| self.vs[self.h - keep + i] != self.temp(c.height as usize + i))
    }

    /// Branches to the block at `depth`: copies the carried values into place
    /// and jumps (or returns, for the function's own block). Leaves the
    /// virtual stack alone, so a conditional branch can fall through.
    fn branch(&mut self, depth: u32) {
        self.last = None;
        let c = self.label(depth);
        if c.kind == FUNC {
            self.ret();
            return;
        }
        let keep = Self::arity(&c);
        for i in 0..keep {
            // Ascending order is safe: a destination is never above its source.
            let d = self.temp(c.height as usize + i);
            self.load(d, self.h - keep + i);
        }
        self.out.head(BR, 0);
        self.jump_word(depth);
    }

    /// The target word of a jump to the block at `depth` (not the function's).
    fn jump_word(&mut self, depth: u32) {
        let at = self.nctl - 1 - depth as usize;
        if self.ctl[at].kind == LOOP {
            self.out.word(self.ctl[at].start);
        } else {
            let mut head = self.ctl[at].fixups;
            self.out.forward(&mut head);
            self.ctl[at].fixups = head;
        }
    }

    /// Returns the top `n` values, `n` being the function's result count.
    fn ret(&mut self) {
        self.last = None;
        let n = self.ctl[0].results as usize;
        let base = self.h - n;
        for i in 0..n {
            let d = self.temp(base + i);
            self.load(d, base + i);
        }
        self.out.head(RETURN, n as u16);
        self.out.word(u32::from(self.temp(base)));
    }

    fn unary(&mut self, op: u16) {
        let a = self.pop();
        let pos = self.out.len;
        let d = self.push();
        self.out.head(op, d);
        self.out.word(u32::from(a));
        self.last = Some(Last {
            pos,
            d,
            op,
            a,
            b: 0,
        });
    }

    fn binary(&mut self, op: u8) {
        let top = self.h - 1;
        let commutes = matches!(op, 0x46 | 0x47 | 0x6a | 0x6c | 0x71..=0x73);
        if has_imm(op) && (self.vs[top] == KONST || (commutes && self.vs[top - 1] == KONST)) {
            // The constant becomes the immediate; for a commutative
            // operation it may be either operand.
            let k = if self.vs[top] == KONST { top } else { top - 1 };
            let imm = self.kv[k] as u32;
            if k == top - 1 {
                self.vs[top - 1] = self.vs[top];
                self.kv[top - 1] = self.kv[top];
            }
            self.h -= 1;
            let a = self.pop();
            let pos = self.out.len;
            let d = self.push();
            let op = IMM + u16::from(op);
            self.out.head(op, d);
            self.out.word(u32::from(a));
            self.out.word(imm);
            self.last = Some(Last {
                pos,
                d,
                op,
                a,
                b: imm,
            });
            return;
        }
        let b = self.pop();
        let a = self.pop();
        let pos = self.out.len;
        let d = self.push();
        self.out.head(u16::from(op), d);
        self.out.pair(a, b);
        self.last = Some(Last {
            pos,
            d,
            op: u16::from(op),
            a,
            b: u32::from(b),
        });
    }

    fn call(&mut self, op: u16, n_params: usize, n_results: usize, imm: &[u32]) {
        self.flush(self.h - n_params, self.h);
        self.last = None;
        self.h -= n_params;
        let base = self.temp(self.h);
        self.out.head(op, base);
        for w in imm {
            self.out.word(*w);
        }
        for _ in 0..n_results {
            self.push();
        }
    }

    /// `local.set` / `local.tee` of local `x`. `tee` leaves the value on the stack.
    ///
    /// The pop is here, once, and not in each way `store_local` writes the
    /// value: a `local.set x` of `x` itself once returned early without it,
    /// and the stale height shifted every slot after it.
    fn set_local(&mut self, x: u16, tee: bool) {
        self.store_local(x, tee);
        if !tee {
            self.h -= 1;
        }
    }

    /// Writes the top of the stack to local `x`, leaving the height alone.
    fn store_local(&mut self, x: u16, tee: bool) {
        let top = self.h - 1;
        let s = self.vs[top];
        if s == x {
            return;
        }
        if s == KONST {
            self.flush_local(x, top);
            self.load(x, top);
            return;
        }
        // Retarget the instruction that produced the value, unless an older
        // lazy read of `x` still needs the old value (copying it out first
        // would come after that instruction).
        if let Some(l) = self.last
            && l.d == s
            && !self.reads_local(x, top)
        {
            self.out.patch_x(l.pos, x);
            self.last = None;
            if tee {
                // The temporary was never written; the value lives in `x`.
                self.vs[top] = x;
            }
            return;
        }
        self.flush_local(x, top);
        self.out.head(COPY, x);
        self.out.word(u32::from(s));
        self.last = None;
    }

    fn end(&mut self) {
        self.nctl -= 1;
        let c = self.ctl[self.nctl];
        let top = c.height as usize + c.results as usize;
        if self.dead {
            self.h = top;
            for h in c.height as usize..top {
                self.vs[h] = self.temp(h);
            }
        } else {
            self.flush(c.height as usize, self.h);
        }
        self.dead = false;
        self.last = None;
        if c.kind == FUNC {
            self.ret();
            return;
        }
        let here = self.out.len as u32;
        if c.kind == IF {
            self.out.resolve(c.else_fixup, here);
        }
        self.out.resolve(c.fixups, here);
    }

    #[allow(clippy::too_many_lines)]
    fn op(&mut self, op: u8, body: &[u8], pc: &mut usize) -> Result<()> {
        match op {
            0x00 => {
                self.out.head(UNREACHABLE, 0);
                self.last = None;
                self.dead = true;
            }
            0x01 => {}
            0x02 | 0x03 => {
                let (p, r) = self.block_type(body, pc)?;
                self.open(if op == 0x02 { BLOCK } else { LOOP }, p, r);
            }
            0x04 => {
                let (p, r) = self.block_type(body, pc)?;
                let c = self.pop();
                // The comparison may fold into the jump only if nothing
                // came between them. Moving it past the copies would be
                // safe too (they write only slots below it), but is rare.
                let last = self.last;
                let len = self.out.len;
                self.open(IF, p, r);
                if self.out.len == len {
                    self.last = last;
                }
                self.cond_jump(c, false);
                let at = self.nctl - 1;
                let mut head = 0;
                self.out.forward(&mut head);
                self.ctl[at].else_fixup = head;
            }
            0x05 => self.else_(),
            0x0b => self.end(),
            0x0c => {
                let l = leb_u32(body, pc);
                self.branch(l);
                self.dead = true;
            }
            0x0d => {
                let l = leb_u32(body, pc);
                let cond = self.pop();
                let c = self.label(l);
                if self.needs_moves(&c) {
                    self.cond_jump(cond, false);
                    let mut skip = 0;
                    self.out.forward(&mut skip);
                    self.branch(l);
                    let here = self.out.len as u32;
                    self.out.resolve(skip, here);
                } else {
                    self.cond_jump(cond, true);
                    self.jump_word(l);
                }
            }
            0x0e => self.br_table(body, pc),
            0x0f => {
                self.ret();
                self.dead = true;
            }
            0x10 => {
                let f = leb_u32(body, pc);
                let ty = self
                    .m
                    .func_type(f)
                    .ok_or(Error::Invalid("unknown function"))?;
                self.call(CALL, ty.param_count(), ty.result_count(), &[f]);
            }
            0x11 => {
                let t = leb_u32(body, pc);
                leb_u32(body, pc); // table index, validated to be 0
                let ty = *self
                    .m
                    .types
                    .get(t as usize)
                    .ok_or(Error::Invalid("unknown type"))?;
                let i = self.pop();
                // The index is read before the arguments are moved, and the
                // moves only write operand slots above it.
                self.call(
                    CALL_INDIRECT,
                    ty.param_count(),
                    ty.result_count(),
                    &[t, u32::from(i)],
                );
            }
            0x1a => {
                self.h -= 1;
            }
            0x1b => {
                let c = self.pop();
                let b = self.pop();
                let a = self.pop();
                let pos = self.out.len;
                let d = self.push();
                self.out.head(SELECT, d);
                self.out.pair(a, b);
                self.out.word(u32::from(c));
                self.result_at(pos, d);
            }
            0x20 => {
                let x = leb_u32(body, pc) as u16;
                self.vs[self.h] = x;
                self.h += 1;
            }
            0x21 | 0x22 => {
                let x = leb_u32(body, pc) as u16;
                self.set_local(x, op == 0x22);
            }
            0x23 => {
                let g = leb_u32(body, pc);
                let pos = self.out.len;
                let d = self.push();
                self.out.head(GLOBAL_GET, d);
                self.out.word(g);
                self.result_at(pos, d);
            }
            0x24 => {
                let g = leb_u32(body, pc);
                let s = self.pop();
                self.out.head(GLOBAL_SET, s);
                self.out.word(g);
                self.last = None;
            }
            0x28..=0x35 => {
                let o = memarg(body, pc);
                let a = self.pop();
                let pos = self.out.len;
                let d = self.push();
                self.out.head(u16::from(op), d);
                self.out.word(u32::from(a));
                self.out.word(o);
                self.result_at(pos, d);
            }
            0x36..=0x3e => {
                let o = memarg(body, pc);
                let v = self.pop();
                let a = self.pop();
                self.out.head(u16::from(op), v);
                self.out.word(u32::from(a));
                self.out.word(o);
                self.last = None;
            }
            0x3f => {
                *pc += 1;
                let pos = self.out.len;
                let d = self.push();
                self.out.head(0x3f, d);
                self.result_at(pos, d);
            }
            0x40 => {
                *pc += 1;
                self.unary(0x40);
            }
            0x41 => {
                let v = leb_i32(body, pc) as u32;
                self.konst(u64::from(v));
            }
            0x42 | 0x44 => {
                let v = if op == 0x42 {
                    leb_i64(body, pc) as u64
                } else {
                    let b = body.get(*pc..*pc + 8).unwrap_or(&[0; 8]);
                    *pc += 8;
                    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
                };
                self.konst(v);
            }
            0x43 => {
                let b = body.get(*pc..*pc + 4).unwrap_or(&[0; 4]);
                *pc += 4;
                let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                self.konst(u64::from(v));
            }
            // Reinterpretations change no bits.
            0xbc..=0xbf => {}
            0x45..=0xc4 => {
                if numeric_arity(op) == 1 {
                    self.unary(u16::from(op));
                } else {
                    self.binary(op);
                }
            }
            0xfc => self.prefixed(body, pc)?,
            _ => return Err(Error::Unsupported("JIT: unsupported opcode")),
        }
        Ok(())
    }

    fn else_(&mut self) {
        let at = self.nctl - 1;
        let c = self.ctl[at];
        if !self.dead {
            self.flush(c.height as usize, self.h);
            self.out.head(BR, 0);
            let mut head = c.fixups;
            self.out.forward(&mut head);
            self.ctl[at].fixups = head;
        }
        let here = self.out.len as u32;
        self.out.resolve(c.else_fixup, here);
        self.ctl[at].else_fixup = 0;
        // The parameters were materialized when the `if` opened.
        self.h = c.height as usize + c.params as usize;
        for h in c.height as usize..self.h {
            self.vs[h] = self.temp(h);
        }
        self.dead = false;
        self.last = None;
    }

    fn br_table(&mut self, body: &[u8], pc: &mut usize) {
        let n = leb_u32(body, pc);
        let labels = *pc;
        let i = self.pop();
        self.last = None;
        self.out.head(BR_TABLE, i);
        self.out.word(n);
        let table = self.out.len;
        let mut p = labels;
        for _ in 0..=n {
            let l = leb_u32(body, &mut p);
            let c = self.label(l);
            if self.needs_moves(&c) {
                self.out.word(0); // set below, to a stub
            } else {
                self.jump_word(l);
            }
        }
        // A stub per target that needs copies (or a return) before the jump.
        let mut p = labels;
        for k in 0..=n as usize {
            let l = leb_u32(body, &mut p);
            let c = self.label(l);
            if self.needs_moves(&c) {
                let here = self.out.len as u32;
                self.out.set(table + k, here);
                self.branch(l);
            }
        }
        *pc = p;
        self.dead = true;
    }

    fn prefixed(&mut self, body: &[u8], pc: &mut usize) -> Result<()> {
        let sub = leb_u32(body, pc);
        match sub {
            0..=7 => self.unary(TRUNC_SAT + sub as u16),
            8 => {
                let seg = leb_u32(body, pc);
                *pc += 1;
                let n = self.pop();
                let src = self.pop();
                let dst = self.pop();
                self.out.head(MEMORY_INIT, n);
                self.out.word(seg);
                self.out.pair(dst, src);
                self.last = None;
            }
            9 => {
                let seg = leb_u32(body, pc);
                self.out.head(DATA_DROP, 0);
                self.out.word(seg);
                self.last = None;
            }
            10 | 11 => {
                *pc += if sub == 10 { 2 } else { 1 };
                let n = self.pop();
                let b = self.pop();
                let dst = self.pop();
                self.out
                    .head(if sub == 10 { MEMORY_COPY } else { MEMORY_FILL }, n);
                self.out.pair(dst, b);
                self.last = None;
            }
            _ => return Err(Error::Unsupported("unsupported 0xFC opcode")),
        }
        Ok(())
    }

    /// Dead code: tracks nesting only, until the `else` or `end` of the block
    /// that went dead.
    fn skip(&mut self, op: u8, body: &[u8], pc: &mut usize) -> Result<()> {
        match op {
            0x02..=0x04 => {
                skip_block_type(body, pc);
                self.dead_depth += 1;
            }
            0x05 if self.dead_depth == 0 => self.else_(),
            0x0b if self.dead_depth == 0 => self.end(),
            0x0b => self.dead_depth -= 1,
            0x0c | 0x0d | 0x10 | 0x20..=0x24 => {
                leb_u32(body, pc);
            }
            0x0e => {
                let n = leb_u32(body, pc);
                for _ in 0..=n {
                    leb_u32(body, pc);
                }
            }
            0x11 => {
                leb_u32(body, pc);
                leb_u32(body, pc);
            }
            0x28..=0x3e => {
                memarg(body, pc);
            }
            0x3f | 0x40 => *pc += 1,
            0x41 => {
                leb_i32(body, pc);
            }
            0x42 => {
                leb_i64(body, pc);
            }
            0x43 => *pc += 4,
            0x44 => *pc += 8,
            0xfc => match leb_u32(body, pc) {
                8 => {
                    leb_u32(body, pc);
                    *pc += 1;
                }
                9 => {
                    leb_u32(body, pc);
                }
                10 => *pc += 2,
                11 => *pc += 1,
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }
}
