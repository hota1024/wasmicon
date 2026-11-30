//! The JIT tier: an app-level option that compiles every function once, at
//! load time, before the first call (docs/decisions.md A-14).
//!
//! The first backend is portable: it translates validated bytecode into a
//! register-style code (`Compiled`) that `exec` runs. Compared with the
//! interpreter, which decodes the bytecode as it goes:
//!
//! - every operand is a frame slot fixed at compile time (the validator
//!   proved the stack height at each instruction), so there is no `sp`;
//!   `local.get` costs nothing and `local.set` usually becomes the
//!   destination of the instruction before it
//! - immediates are decoded and branch targets resolved once, so no LEB128
//!   and no side table lookup at run time
//!
//! The semantics are the interpreter's: numeric instructions outside the hot
//! set go through `interp::numeric`, memory goes through `load_at` /
//! `store_at`, host calls through the same `Resolver::call`. A trap happens
//! at the same instruction with the same reason, so traces match (docs/decisions.md D-10).
//!
//! # Code layout
//!
//! A `u32` stream. The first word of an instruction is `op | x << 16`, where
//! `op` is one of the constants below and `x` is usually the destination
//! slot. Slots are 16 bits and index the frame: locals first (`0 ..
//! frame_slots`), then the operand stack (`frame_slots + height`). Two slots
//! share a word as `a | b << 16`. Numeric and memory instructions keep their
//! Wasm opcode as `op`.
//!
//! # The `jit` feature
//!
//! Without it, `compile` and `exec` are left out (about 34 KB of firmware
//! text), `compile` always fails and `AVAILABLE` is false. The types stay,
//! so a port reads the app's request the same way with or without the tier
//! and interprets when the tier is not built in.

// Without the feature, the layout below is only kept for its documentation.
#![cfg_attr(not(feature = "jit"), allow(dead_code))]

#[cfg(feature = "jit")]
mod compile;
#[cfg(feature = "jit")]
mod exec;

#[cfg(feature = "jit")]
pub use compile::compile;
#[cfg(feature = "jit")]
pub(crate) use exec::invoke;

/// Whether this build carries the JIT tier (the `jit` feature).
pub const AVAILABLE: bool = cfg!(feature = "jit");

/// Without the `jit` feature: the tier is not built in.
///
/// # Errors
/// Always `Unsupported`.
#[cfg(not(feature = "jit"))]
pub fn compile<'a>(
    _m: &crate::Module<'_, '_>,
    _v: &crate::validate::Validated<'_>,
    _arena: &mut crate::Arena<'a>,
    _scratch: &mut crate::Arena<'_>,
) -> crate::Result<Compiled<'a>> {
    Err(crate::Error::Unsupported("JIT tier not built in"))
}

/// Compiled code of every defined function of one module.
#[derive(Clone, Copy)]
pub struct Compiled<'a> {
    /// Every function's code, one after another.
    pub(crate) code: &'a [u32],
    /// Start of each defined function in `code`, in function order.
    pub(crate) entry: &'a [u32],
}

impl Compiled<'_> {
    /// Size in bytes, for the boot line.
    #[must_use]
    pub fn bytes(&self) -> usize {
        (self.code.len() + self.entry.len()) * 4
    }
}

// Operations that are not a Wasm opcode. Formats in brackets, one per word.

/// `[op]`: traps with `unreachable`.
pub(crate) const UNREACHABLE: u16 = 0x100;
/// `[op|d] [s]`: `d = s`.
pub(crate) const COPY: u16 = 0x101;
/// `[op] [target]`.
pub(crate) const BR: u16 = 0x102;
/// `[op|c] [target]`: jumps when `c` (as i32) is not 0.
pub(crate) const BR_IF: u16 = 0x103;
/// `[op|c] [target]`: jumps when `c` (as i32) is 0.
pub(crate) const BR_UNLESS: u16 = 0x104;
/// `[op|i] [n] [target]{n + 1}`: the last target is the default.
pub(crate) const BR_TABLE: u16 = 0x105;
/// `[op|n] [src]`: copies `n` slots from `src` to slot 0 and leaves the frame.
pub(crate) const RETURN: u16 = 0x106;
/// `[op|base] [func]`: the arguments start at `base`, where the results land.
pub(crate) const CALL: u16 = 0x107;
/// `[op|base] [type] [i]`: as `CALL`, through table element `i`.
pub(crate) const CALL_INDIRECT: u16 = 0x108;
/// `[op|d] [a|b] [c]`: `d = c != 0 ? a : b`.
pub(crate) const SELECT: u16 = 0x109;
/// `[op|d] [global]`.
pub(crate) const GLOBAL_GET: u16 = 0x10a;
/// `[op|s] [global]`.
pub(crate) const GLOBAL_SET: u16 = 0x10b;
/// `[op|d] [bits]`: an i32 or f32 constant.
pub(crate) const CONST32: u16 = 0x10c;
/// `[op|d] [low] [high]`: an i64 or f64 constant.
pub(crate) const CONST64: u16 = 0x10d;
/// `[op|d] [a]`: `0xfc 0..=7` (`trunc_sat`), `op = TRUNC_SAT + n`.
pub(crate) const TRUNC_SAT: u16 = 0x110;
/// `[op|n] [segment] [dst|src]`.
pub(crate) const MEMORY_INIT: u16 = 0x118;
/// `[op] [segment]`.
pub(crate) const DATA_DROP: u16 = 0x119;
/// `[op|n] [dst|src]`.
pub(crate) const MEMORY_COPY: u16 = 0x11a;
/// `[op|n] [dst|value]`.
pub(crate) const MEMORY_FILL: u16 = 0x11b;

/// `IMM + op`, `op` one of `has_imm`: `[op|d] [a] [imm]`, an i32 binary
/// operation whose right operand is a constant.
pub(crate) const IMM: u16 = 0x200;
/// `BR_CMP + op`, `op` an i32 comparison (`0x46..=0x4f`): `[op|a] [b]
/// [target]`, jumps when the comparison holds.
pub(crate) const BR_CMP: u16 = 0x300;
/// `BR_CMP_IMM + op`: as `BR_CMP` with a constant `b`: `[op|a] [imm] [target]`.
pub(crate) const BR_CMP_IMM: u16 = 0x380;

// Wasm opcodes used as `op`:
//
// - loads `0x28..=0x35`: `[op|d] [addr] [offset]`
// - stores `0x36..=0x3e`: `[op|value] [addr] [offset]`
// - `memory.size` `0x3f`: `[op|d]`; `memory.grow` `0x40`: `[op|d] [delta]`
// - numeric `0x45..=0xc4`: `[op|d] [a]` (unary) or `[op|d] [a|b]` (binary)

/// The i32 binary operations that have an `IMM` form.
pub(crate) const fn has_imm(op: u8) -> bool {
    matches!(op, 0x46..=0x4f | 0x6a..=0x6c | 0x71..=0x76)
}

/// The comparison that holds exactly when `op` (`0x46..=0x4f`) does not.
pub(crate) const fn negate(op: u8) -> u8 {
    match op {
        0x46 => 0x47,
        0x47 => 0x46,
        0x48 => 0x4e,
        0x4e => 0x48,
        0x49 => 0x4f,
        0x4f => 0x49,
        0x4a => 0x4c,
        0x4c => 0x4a,
        0x4b => 0x4d,
        _ => 0x4b,
    }
}

/// Number of operands of a numeric opcode (`0x45..=0xc4`). The
/// reinterpretations (`0xbc..=0xbf`) are unary too; the compiler emits
/// nothing for them, since a slot holds bits.
pub(crate) const fn numeric_arity(op: u8) -> u8 {
    match op {
        0x45 | 0x50 | 0x67..=0x69 | 0x79..=0x7b | 0x8b..=0x91 | 0x99..=0x9f | 0xa7..=0xc4 => 1,
        _ => 2,
    }
}
