//! The device backends this build carries (docs/firmware-manager.md §8).
//!
//! - Each backend is a Cargo feature (`backend-ili9341`, `backend-st7789`,
//!   `backend-tab5`), on by default. A firmware built without one keeps
//!   reading a config slot that names it: the entry costs only that device,
//!   never the roles (docs/device-layer.md §5.2), and the boot line says why.
//! - The XPT2046 touch backend rides on the ILI9341's bus, so it comes with
//!   `backend-ili9341`; the Tab5's touch panel comes with its display.
//! - `Absent` stands in for a backend that is left out. It has no values,
//!   so every path that would drive one is unreachable and the compiler drops
//!   the driver's code.

use crate::{Board, BoardResult, Pixels, Rect};

/// The display drivers this build carries, as `roles::DisplayConfig::driver`
/// spells them.
pub const DISPLAY: &[&str] = &[
    #[cfg(feature = "backend-ili9341")]
    "ili9341",
    #[cfg(feature = "backend-st7789")]
    "st7789",
    #[cfg(feature = "backend-tab5")]
    "tab5",
];

/// The touch drivers this build carries, as `roles::TouchConfig::driver`
/// spells them.
pub const TOUCH: &[&str] = &[
    #[cfg(feature = "backend-tab5")]
    "tab5",
    #[cfg(feature = "backend-ili9341")]
    "xpt2046",
];

/// Each touch driver and the display backend it comes with, whatever this
/// build carries: what `wasmicon fw build` writes in the manifest of a build
/// with some backends left out. `TOUCH` follows it (`tests/backends.rs`).
pub const TOUCH_WITH: &[(&str, &str)] = &[("tab5", "tab5"), ("xpt2046", "ili9341")];

/// Whether this build carries display driver `name`. A `const fn`, so a
/// check on a profile's constant list costs no code in the firmware.
#[must_use]
pub const fn has_display(name: &str) -> bool {
    contains(DISPLAY, name)
}

/// Whether this build carries touch driver `name`, as `has_display`.
#[must_use]
pub const fn has_touch(name: &str) -> bool {
    contains(TOUCH, name)
}

/// Whether `list` holds `name`, in a `const fn`.
#[must_use]
pub const fn contains(list: &[&str], name: &str) -> bool {
    let mut i = 0;
    while i < list.len() {
        if list[i].len() == name.len() && starts_with(list[i].as_bytes(), name.as_bytes()) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether some name of `listed` is in `built`, in a `const fn`.
#[must_use]
pub const fn any_in(listed: &[&str], built: &[&str]) -> bool {
    let mut i = 0;
    while i < listed.len() {
        if contains(built, listed[i]) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether `a` starts with `b`, in a `const fn`.
const fn starts_with(a: &[u8], b: &[u8]) -> bool {
    if a.len() < b.len() {
        return false;
    }
    let mut i = 0;
    while i < b.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// A backend this build leaves out. It has no values: `Hal` holds an
/// `Option<Absent>` that is always `None`, and the methods below, which
/// mirror the ILI9341 and XPT2046 backends, can never run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Absent {}

impl Absent {
    /// Never runs (`Absent` has no values).
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        match *self {}
    }

    /// Never runs (`Absent` has no values).
    ///
    /// # Errors
    /// None.
    pub fn init<B: Board>(&mut self, _b: &mut B) -> BoardResult<()> {
        match *self {}
    }

    /// Never runs (`Absent` has no values).
    ///
    /// # Errors
    /// None.
    pub fn fill_rect<B: Board>(&mut self, _b: &mut B, _r: Rect, _color: u16) -> BoardResult<()> {
        match *self {}
    }

    /// Never runs (`Absent` has no values).
    ///
    /// # Errors
    /// None.
    pub fn write_rect<B: Board>(
        &mut self,
        _b: &mut B,
        _r: Rect,
        _pixels: &[u8],
    ) -> BoardResult<()> {
        match *self {}
    }

    /// Never runs (`Absent` has no values).
    ///
    /// # Errors
    /// None.
    pub fn write_expanded<B: Board>(
        &mut self,
        _b: &mut B,
        _r: Rect,
        _pixels: Pixels<'_>,
        _scale: u32,
    ) -> BoardResult<()> {
        match *self {}
    }

    /// Never runs (`Absent` has no values).
    ///
    /// # Errors
    /// None.
    pub fn read<B: Board>(&mut self, _b: &mut B, _buf: &mut [u8]) -> BoardResult<usize> {
        match *self {}
    }
}
