//! Which tier runs the app (docs/decisions.md A-14).
//!
//! The app asks for the JIT with `slot::FLAG_JIT` in its slot header; the
//! firmware has the tier when it is built with the port's `jit` feature
//! (`wasmicon_core::jit::AVAILABLE`). Every port decides here, so the boot
//! line is the same on every board.

use wasmicon_core::jit::{self, Compiled};
use wasmicon_core::validate::Validated;
use wasmicon_core::{Arena, Module, Result};

use crate::serial::{LineKind, Serial};

/// Printed when the app asks for the JIT and this firmware does not have
/// it. The app still runs, interpreted: the tiers give the same traces
/// (docs/decisions.md D-10), so only the speed differs.
pub const NOT_BUILT_IN: &[u8] =
    b"wasmicon: the app asks for the jit, this firmware has none; interpreting";

/// Compiles the module when the app asks for the JIT (`want`) and the
/// firmware has it; otherwise `None`, which interprets. Called after
/// `Exec::new` and before `instantiate`, which hands the rest of the arena
/// to linear memory.
///
/// # Errors
/// Whatever `jit::compile` reports (the arena is too small for the code, or
/// a frame is too large). Not a silent fallback: the app asked for the JIT
/// and `wasmicon check` reports the same failure.
pub fn compile<'a>(
    want: bool,
    m: &Module<'_, '_>,
    v: &Validated<'_>,
    arena: &mut Arena<'a>,
    scratch: &mut Arena<'_>,
    serial: &mut impl Serial,
) -> Result<Option<Compiled<'a>>> {
    if !want {
        return Ok(None);
    }
    if !jit::AVAILABLE {
        serial.write_line(LineKind::Firmware, &[NOT_BUILT_IN]);
        return Ok(None);
    }
    jit::compile(m, v, arena, scratch).map(Some)
}
