//! Stands in for the Tab5 panel's backend (`tab5.rs`) in a build without
//! `backend-tab5` (docs/firmware-manager.md §8).
//!
//! - `Tab5` has no values, so the board's drawing and touch paths can never
//!   run and the compiler drops them; `main` never hands the board the
//!   panel's parts.
//! - The methods mirror the ones `board.rs` calls on `tab5::Tab5`.

use wasmicon_port::Rect;

/// The panel once up; never built here.
pub enum Tab5 {}

impl Tab5 {
    pub const SIZE: (u32, u32) = wasmicon_port::roles::TAB5_SIZE;

    pub fn fill_rect(&mut self, _r: Rect, _color: u16) {
        match *self {}
    }

    pub fn write_rect(&mut self, _r: Rect, _pixels: &[u8]) {
        match *self {}
    }

    pub fn present(&mut self) {
        match *self {}
    }

    pub fn touch_reset(&mut self) -> Result<(), ()> {
        match *self {}
    }

    pub fn touch_read(&mut self, _buf: &mut [u8]) -> Result<usize, ()> {
        match *self {}
    }
}
