//! Locks in that a board keeps console input only for an app that imports
//! `console.read` (docs/console-proposal.md §5): linking the import tells the
//! board, linking `write` alone does not, and the end of the app
//! (`Hal::release_all`) tells it to drop input again.

use wasmicon_core::generated::ErrorCode;
use wasmicon_core::generated::gpio::{Level, PinMode};
use wasmicon_core::generated::i2c::Speed;
use wasmicon_core::generated::spi::Mode as SpiMode;
use wasmicon_core::instance::{ExternType, Resolver};
use wasmicon_core::types::FuncType;
use wasmicon_port::{Board, BoardResult, Hal};

/// A board that records whether it was told to keep input.
#[derive(Default)]
struct Probe {
    keep: bool,
}

impl Probe {
    fn releases(&mut self) {
        self.keep = false;
    }
}

impl Board for Probe {
    fn gpio_count(&self) -> u32 {
        32
    }
    fn gpio_configure(&mut self, _index: u32, _mode: PinMode) -> BoardResult<()> {
        Ok(())
    }
    fn gpio_write(&mut self, _index: u32, _level: Level) -> BoardResult<()> {
        Ok(())
    }
    fn gpio_read(&mut self, _index: u32) -> BoardResult<Level> {
        Ok(Level::Low)
    }
    fn gpio_release(&mut self, _index: u32) {}
    fn i2c_open(&mut self, _index: u32, _speed: Speed) -> BoardResult<()> {
        Ok(())
    }
    fn i2c_write(&mut self, _index: u32, _address: u16, _data: &[u8]) -> BoardResult<()> {
        Ok(())
    }
    fn i2c_read(&mut self, _index: u32, _address: u16, _buf: &mut [u8]) -> BoardResult<usize> {
        Err(ErrorCode::Nack)
    }
    fn i2c_write_read(
        &mut self,
        _index: u32,
        _address: u16,
        _data: &[u8],
        _buf: &mut [u8],
    ) -> BoardResult<usize> {
        Err(ErrorCode::Nack)
    }
    fn i2c_close(&mut self, _index: u32) {}
    fn spi_open(&mut self, _index: u32, _frequency_hz: u32, _mode: SpiMode) -> BoardResult<()> {
        Ok(())
    }
    fn spi_write(&mut self, _index: u32, _data: &[u8]) -> BoardResult<()> {
        Ok(())
    }
    fn spi_transfer(&mut self, _index: u32, _data: &[u8], _buf: &mut [u8]) -> BoardResult<usize> {
        Err(ErrorCode::Unsupported)
    }
    fn spi_close(&mut self, _index: u32) {}
    fn now_us(&mut self) -> u64 {
        0
    }
    fn sleep_ms(&mut self, _ms: u32) {}
    fn sleep_us(&mut self, _us: u32) {}
    fn console_write(&mut self, _data: &[u8]) {}
    fn console_keep_input(&mut self) {
        self.keep = true;
    }
    fn console_release_input(&mut self) {
        self.releases();
    }
    fn trace(&mut self, _line: &[u8]) {}
}

const I32: u8 = 0x7f;

#[test]
fn linking_read_keeps_input_and_write_alone_does_not() {
    let mut hal = Hal::new(Probe::default(), false);
    let write = FuncType::new(&[I32, I32], &[]);
    assert!(
        hal.resolve(
            "wasmicon:hal/console@0.1.0",
            "write",
            &ExternType::Func(write)
        )
        .is_some()
    );
    assert!(!hal.board_mut().keep, "write alone keeps nothing");
    let read = FuncType::new(&[I32; 5], &[I32]);
    assert!(
        hal.resolve(
            "wasmicon:hal/console@0.1.0",
            "read",
            &ExternType::Func(read)
        )
        .is_some()
    );
    assert!(hal.board_mut().keep, "read keeps input");
    hal.release_all();
    assert!(
        !hal.board_mut().keep,
        "the end of the app drops input again"
    );
}
