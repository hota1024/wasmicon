//! Locks in the `uart.port` host calls of `Hal` (wit/uart.wit,
//! docs/abi-spec.md §7, §9): the argument and index checks every board shares,
//! the handle lifecycle, the read's timeout loop over `Board::uart_take`, and
//! the trace lines. A port only implements the `Board` methods, so a check
//! that slipped into one port would make its traces differ from the others
//! (docs/decisions.md P-13).

use std::collections::VecDeque;

use wasmicon_core::generated::gpio::{Level, PinMode};
use wasmicon_core::generated::i2c::Speed;
use wasmicon_core::generated::spi::Mode as SpiMode;
use wasmicon_core::generated::uart::{Parity, StopBits};
use wasmicon_core::generated::{self, ErrorCode};
use wasmicon_core::instance::Resolver;
use wasmicon_port::roles::UartPins;
use wasmicon_port::{Board, BoardResult, Hal, UartConfig, UartTake};

const UART: &str = "wasmicon:hal/uart@0.1.0";
const PINS: UartPins = UartPins { tx: 17, rx: 18 };

const INVALID_ARGUMENT: u64 = 1;
const INVALID_HANDLE: u64 = 2;
const BUSY: u64 = 3;
const TIMEOUT: u64 = 4;
const IO: u64 = 6;
const UNSUPPORTED: u64 = 7;

/// A board whose UART receives what the test puts in `rx`, `arrive_after`
/// polls after it is asked for. Its clock moves `poll_us` (1 ms if 0) per
/// `poll`, and by the time slept if `sleep_moves_clock`.
#[derive(Default)]
struct UartBoard {
    trace: Vec<String>,
    events: Vec<String>,
    rx: VecDeque<u8>,
    /// Bytes that land in `rx` once `polls` reaches `arrive_at`.
    pending: Vec<u8>,
    arrive_at: u32,
    lost: bool,
    now: u64,
    polls: u32,
    takes: u32,
    poll_us: u64,
    sleep_moves_clock: bool,
    /// Every `sleep_us` the board was asked for.
    sleeps: Vec<u32>,
}

impl Board for UartBoard {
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
        self.now
    }
    fn sleep_ms(&mut self, _ms: u32) {}
    fn sleep_us(&mut self, us: u32) {
        self.sleeps.push(us);
        if self.sleep_moves_clock {
            self.now += u64::from(us);
        }
    }
    fn log(&mut self, _level: generated::log::Level, _message: &[u8]) {}
    fn trace(&mut self, line: &[u8]) {
        self.trace.push(String::from_utf8_lossy(line).into_owned());
    }

    fn uart_open(
        &mut self,
        index: u32,
        pins: Option<UartPins>,
        config: UartConfig,
    ) -> BoardResult<()> {
        let pins = pins.ok_or(ErrorCode::Unsupported)?;
        self.events.push(format!(
            "open {index} tx={} rx={} baud={} parity={} stop={}",
            pins.tx, pins.rx, config.baud, config.parity as u32, config.stop_bits as u32
        ));
        Ok(())
    }

    fn uart_write(&mut self, index: u32, data: &[u8]) -> BoardResult<()> {
        self.events.push(format!("write {index} {data:02x?}"));
        Ok(())
    }

    fn uart_flush(&mut self, index: u32) -> BoardResult<()> {
        self.events.push(format!("flush {index}"));
        Ok(())
    }

    fn uart_take(&mut self, _index: u32, buf: &mut [u8]) -> BoardResult<UartTake> {
        self.takes += 1;
        if self.lost {
            self.lost = false;
            self.rx.clear();
            return Err(ErrorCode::Io);
        }
        if self.rx.len() < buf.len() {
            return Ok(UartTake::Waiting);
        }
        for b in buf.iter_mut() {
            *b = self.rx.pop_front().unwrap_or_default();
        }
        Ok(UartTake::Taken)
    }

    fn uart_close(&mut self, index: u32) {
        self.events.push(format!("close {index}"));
    }

    fn poll(&mut self) {
        self.polls += 1;
        self.now += if self.poll_us == 0 {
            1000
        } else {
            self.poll_us
        };
        if self.polls == self.arrive_at {
            self.rx.extend(self.pending.drain(..));
        }
    }
}

/// A board that keeps every default `uart_*` method: a port without a guest
/// UART, as every board port is until it implements one.
struct PlainBoard;

impl Board for PlainBoard {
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
    fn log(&mut self, _level: generated::log::Level, _message: &[u8]) {}
    fn trace(&mut self, _line: &[u8]) {}
}

fn host(name: &str) -> u32 {
    u32::from(
        generated::resolve(UART, name)
            .expect("not in the import table")
            .host_fn
            .index(),
    )
}

/// Calls `name` and returns its status. A trap fails the test.
fn call<B: Board>(hal: &mut Hal<B>, name: &str, args: &[u64], mem: &mut [u8]) -> u64 {
    let mut out = [0u64; 1];
    if let Err(e) = hal.call(host(name), args, &mut out, mem) {
        panic!("{name} trapped: {} [{}]", e.reason(), e.kind().name());
    }
    out[0]
}

/// `open(index, baud, parity, stop-bits)` with the handle at offset 0.
fn open<B: Board>(hal: &mut Hal<B>, mem: &mut [u8], args: [u64; 4]) -> u64 {
    call(
        hal,
        "[static]port.open",
        &[args[0], args[1], args[2], args[3], 0],
        mem,
    )
}

/// `read(handle, len, timeout-ms)` into offset 64, `cap` bytes, `len-out` at 8.
fn read<B: Board>(
    hal: &mut Hal<B>,
    mem: &mut [u8],
    handle: u64,
    len: u64,
    timeout: u64,
    cap: u64,
) -> u64 {
    call(
        hal,
        "[method]port.read",
        &[handle, len, timeout, 64, cap, 8],
        mem,
    )
}

fn wired() -> Hal<UartBoard> {
    Hal::new(UartBoard::default(), true).with_uart(Some(PINS))
}

#[test]
fn open_checks_its_arguments_before_the_index() {
    let mut mem = [0u8; 256];
    let mut hal = wired();
    // Baud out of 1200..=1000000, or an undefined enum: invalid-argument,
    // whatever the index.
    for args in [
        [1, 1199, 0, 0],
        [1, 1_000_001, 0, 0],
        [1, 115_200, u64::from(Parity::COUNT), 0],
        [1, 115_200, 0, u64::from(StopBits::COUNT)],
        [0, 0, 0, 0],
        [7, 115_200, 9, 0],
    ] {
        assert_eq!(open(&mut hal, &mut mem, args), INVALID_ARGUMENT, "{args:?}");
    }
    // Index 0 is the host's on every board; any index but 1 is not the guest's.
    assert_eq!(open(&mut hal, &mut mem, [0, 115_200, 0, 0]), BUSY);
    for index in [2, 3, 0xffff_ffff] {
        assert_eq!(
            open(&mut hal, &mut mem, [index, 115_200, 0, 0]),
            UNSUPPORTED
        );
    }
    assert!(
        hal.board_mut().events.is_empty(),
        "the board was never asked"
    );
    // The ends of the range are accepted.
    assert_eq!(open(&mut hal, &mut mem, [1, 1200, 2, 1]), 0);
    assert_eq!(&mem[..4], &1u32.to_le_bytes(), "handle 1");
    assert_eq!(
        hal.board_mut().events,
        ["open 1 tx=17 rx=18 baud=1200 parity=2 stop=1"]
    );
    // Open already.
    assert_eq!(open(&mut hal, &mut mem, [1, 1_000_000, 0, 0]), BUSY);
}

#[test]
fn without_pins_the_guest_uart_is_unsupported() {
    let mut mem = [0u8; 64];
    // A board whose UART needs pins, with no `@uart1=` line in the slot.
    let mut hal = Hal::new(UartBoard::default(), true);
    assert_eq!(open(&mut hal, &mut mem, [1, 115_200, 0, 0]), UNSUPPORTED);
    assert!(hal.board_mut().events.is_empty());
    // A port without a guest UART keeps the trait's defaults.
    let mut plain = Hal::new(PlainBoard, false).with_uart(Some(PINS));
    assert_eq!(open(&mut plain, &mut mem, [1, 115_200, 0, 0]), UNSUPPORTED);
    // Its handle never existed.
    assert_eq!(read(&mut plain, &mut mem, 1, 1, 0, 1), INVALID_HANDLE);
}

#[test]
fn write_flush_and_drop_follow_the_handle() {
    let mut mem = [0u8; 256];
    let mut hal = wired();
    mem[100..105].copy_from_slice(b"hello");
    // No open handle yet.
    for handle in [0, 1, 2] {
        assert_eq!(
            call(&mut hal, "[method]port.write", &[handle, 100, 5], &mut mem),
            INVALID_HANDLE
        );
        assert_eq!(
            call(&mut hal, "[method]port.flush", &[handle], &mut mem),
            INVALID_HANDLE
        );
    }
    assert_eq!(open(&mut hal, &mut mem, [1, 115_200, 0, 0]), 0);
    assert_eq!(
        call(&mut hal, "[method]port.write", &[1, 100, 0], &mut mem),
        INVALID_ARGUMENT,
        "an empty write"
    );
    assert_eq!(
        call(&mut hal, "[method]port.write", &[1, 100, 5], &mut mem),
        0
    );
    assert_eq!(call(&mut hal, "[method]port.flush", &[1], &mut mem), 0);
    call(&mut hal, "[resource-drop]port", &[1], &mut mem);
    // Dropping again, or an invalid handle, is ignored.
    call(&mut hal, "[resource-drop]port", &[1], &mut mem);
    call(&mut hal, "[resource-drop]port", &[0], &mut mem);
    assert_eq!(
        call(&mut hal, "[method]port.flush", &[1], &mut mem),
        INVALID_HANDLE
    );
    assert_eq!(
        hal.board_mut().events,
        [
            "open 1 tx=17 rx=18 baud=115200 parity=0 stop=0",
            "write 1 [68, 65, 6c, 6c, 6f]",
            "flush 1",
            "close 1",
        ]
    );
    // Released, so it opens again.
    assert_eq!(open(&mut hal, &mut mem, [1, 115_200, 0, 0]), 0);
}

#[test]
fn read_checks_the_length() {
    let mut mem = [0u8; 256];
    let mut hal = wired();
    assert_eq!(open(&mut hal, &mut mem, [1, 115_200, 0, 0]), 0);
    hal.board_mut().rx.extend([0u8; 64]);
    // 1 to 32 bytes, and no more than `cap`.
    for (len, cap) in [(0, 32), (33, 64), (5, 4)] {
        assert_eq!(
            read(&mut hal, &mut mem, 1, len, 0, cap),
            INVALID_ARGUMENT,
            "{len}"
        );
    }
    assert_eq!(hal.board_mut().takes, 0, "the board was never asked");
    assert_eq!(read(&mut hal, &mut mem, 1, 32, 0, 32), 0);
    assert_eq!(&mem[8..12], &32u32.to_le_bytes(), "len-out = len");
}

#[test]
fn read_waits_until_its_deadline_and_consumes_nothing_on_timeout() {
    let mut mem = [0u8; 256];
    let mut hal = wired();
    assert_eq!(open(&mut hal, &mut mem, [1, 115_200, 0, 0]), 0);
    hal.board_mut().rx.extend(*b"abc");

    // `timeout-ms` = 0 takes only what is buffered: one attempt, no wait.
    assert_eq!(read(&mut hal, &mut mem, 1, 4, 0, 4), TIMEOUT);
    assert_eq!((hal.board_mut().takes, hal.board_mut().polls), (1, 0));

    // 5 ms: polled until the clock passes the deadline, then one last try.
    // Between tries it sleeps one frame (86 us at 115200 baud), except
    // after the poll that reached the deadline.
    assert_eq!(read(&mut hal, &mut mem, 1, 4, 5, 4), TIMEOUT);
    assert_eq!(hal.board_mut().polls, 5);
    assert_eq!(hal.board_mut().takes, 1 + 6);
    assert_eq!(hal.board_mut().sleeps, [86; 4]);

    // Nothing was consumed: the three bytes are still there.
    assert_eq!(read(&mut hal, &mut mem, 1, 3, 0, 3), 0);
    assert_eq!(&mem[64..67], b"abc");

    // Bytes that arrive while the read waits are taken.
    let b = hal.board_mut();
    b.pending = b"late".to_vec();
    b.arrive_at = b.polls + 3;
    assert_eq!(read(&mut hal, &mut mem, 1, 4, 100, 4), 0);
    assert_eq!(&mem[64..68], b"late");
}

#[test]
fn read_sleeps_between_tries_but_not_past_its_deadline() {
    use wasmicon_port::{UART_MAX_PAUSE_US, uart_pause_us};
    // One 10-bit frame, at most 100 us.
    assert_eq!(uart_pause_us(1200), UART_MAX_PAUSE_US);
    assert_eq!(uart_pause_us(115_200), 86);
    assert_eq!(uart_pause_us(1_000_000), 10);

    let mut mem = [0u8; 256];
    let mut hal = wired();
    assert_eq!(open(&mut hal, &mut mem, [1, 1200, 0, 0]), 0);
    let b = hal.board_mut();
    b.poll_us = 30;
    b.sleep_moves_clock = true;
    // 1 ms: each round is a 30 us poll and a 100 us sleep; the eighth
    // sleep stops at the deadline (60 us), and the try after it, at the
    // deadline, is the last.
    assert_eq!(read(&mut hal, &mut mem, 1, 1, 1, 1), TIMEOUT);
    let b = hal.board_mut();
    assert_eq!(b.sleeps, [100, 100, 100, 100, 100, 100, 100, 60]);
    assert_eq!(b.now, 1000);
    assert_eq!(b.takes, 9);

    // A byte that arrives in the last round is taken by the try at the
    // deadline.
    let b = hal.board_mut();
    b.now = 0;
    b.sleeps.clear();
    b.pending = b"x".to_vec();
    b.arrive_at = b.polls + 8;
    assert_eq!(read(&mut hal, &mut mem, 1, 1, 1, 1), 0);
    assert_eq!(mem[64], b'x');
}

#[test]
fn a_loss_is_io_and_traced_like_the_other_reads() {
    let mut mem = [0u8; 256];
    let mut hal = wired();
    assert_eq!(open(&mut hal, &mut mem, [1, 115_200, 0, 0]), 0);
    mem[100..105].copy_from_slice(b"hello");
    assert_eq!(
        call(&mut hal, "[method]port.write", &[1, 100, 5], &mut mem),
        0
    );
    hal.board_mut().rx.extend(*b"hello");
    assert_eq!(read(&mut hal, &mut mem, 1, 5, 100, 32), 0);
    hal.board_mut().lost = true;
    assert_eq!(read(&mut hal, &mut mem, 1, 1, 100, 32), IO);
    assert_eq!(read(&mut hal, &mut mem, 1, 1, 0, 32), TIMEOUT);
    call(&mut hal, "[resource-drop]port", &[1], &mut mem);
    // docs/abi-spec.md §9: the timeout is an argument; a successful read
    // carries `len=<n> data=...`.
    assert_eq!(
        hal.board_mut().trace,
        [
            "> wasmicon:hal/uart@0.1.0/[static]port.open(1, 115200, 0, 0)",
            "< 0 [1]",
            "> wasmicon:hal/uart@0.1.0/[method]port.write(1, 0x68656c6c6f)",
            "< 0",
            "> wasmicon:hal/uart@0.1.0/[method]port.read(1, 5, 100)",
            "< 0 [len=5 data=0x68656c6c6f]",
            "> wasmicon:hal/uart@0.1.0/[method]port.read(1, 1, 100)",
            "< 6",
            "> wasmicon:hal/uart@0.1.0/[method]port.read(1, 1, 0)",
            "< 4",
            "> wasmicon:hal/uart@0.1.0/[resource-drop]port(1)",
            "<",
        ]
    );
}

#[test]
fn a_buffer_outside_memory_traps_before_anything_is_taken() {
    let mut mem = [0u8; 64];
    let mut hal = wired();
    assert_eq!(open(&mut hal, &mut mem, [1, 115_200, 0, 0]), 0);
    hal.board_mut().rx.extend(*b"abcd");
    let mut out = [0u64; 1];
    let r = hal.call(
        host("[method]port.read"),
        &[1, 4, 0, 62, 4, 8],
        &mut out,
        &mut mem,
    );
    assert!(r.is_err(), "the buffer runs past memory");
    assert_eq!(hal.board_mut().takes, 0);
    assert_eq!(hal.board_mut().rx.len(), 4);

    // The same for a length out-pointer past memory: the bytes stay in the
    // receive buffer, so the host replay (which never consumes a line for a
    // trap) and a board agree.
    let r = hal.call(
        host("[method]port.read"),
        &[1, 4, 0, 16, 4, 61],
        &mut out,
        &mut mem,
    );
    assert!(r.is_err(), "len-out runs past memory");
    assert_eq!(hal.board_mut().takes, 0);
    assert_eq!(hal.board_mut().rx.len(), 4);
    // A read with both in memory still gets every byte.
    assert_eq!(
        call(
            &mut hal,
            "[method]port.read",
            &[1, 4, 0, 16, 4, 8],
            &mut mem
        ),
        0
    );
    assert_eq!(&mem[16..20], b"abcd");
}

/// The pins of the guest's UART are not GPIOs the guest may open, whether
/// the UART is open or not: `invalid-argument`, as for a display or touch
/// backend's pins, so a pin never has two owners.
#[test]
fn gpio_open_refuses_the_uart_pins() {
    let gpio = |name: &str| {
        u32::from(
            generated::resolve("wasmicon:hal/gpio@0.1.0", name)
                .expect("not in the import table")
                .host_fn
                .index(),
        )
    };
    let pin_open = |hal: &mut Hal<UartBoard>, mem: &mut [u8], index: u64| {
        let mut out = [0u64; 1];
        if hal
            .call(gpio("[static]pin.open"), &[index, 0, 0], &mut out, mem)
            .is_err()
        {
            panic!("pin.open trapped");
        }
        out[0]
    };
    let mut mem = [0u8; 64];
    let mut hal = wired();
    for pin in [PINS.tx, PINS.rx] {
        assert_eq!(
            pin_open(&mut hal, &mut mem, u64::from(pin)),
            INVALID_ARGUMENT,
            "GPIO{pin} before open"
        );
    }
    assert_eq!(open(&mut hal, &mut mem, [1, 115_200, 0, 0]), 0);
    for pin in [PINS.tx, PINS.rx] {
        assert_eq!(
            pin_open(&mut hal, &mut mem, u64::from(pin)),
            INVALID_ARGUMENT,
            "GPIO{pin} while open"
        );
    }
    // Any other pin opens, and without UART pins these do too.
    assert_eq!(pin_open(&mut hal, &mut mem, 16), 0);
    let mut plain = Hal::new(UartBoard::default(), true);
    assert_eq!(pin_open(&mut plain, &mut mem, u64::from(PINS.tx)), 0);
}

#[test]
fn release_all_closes_the_uart_without_a_trace_line() {
    let mut mem = [0u8; 64];
    let mut hal = wired();
    assert_eq!(open(&mut hal, &mut mem, [1, 115_200, 0, 0]), 0);
    let lines = hal.board_mut().trace.len();
    hal.release_all();
    assert_eq!(
        hal.board_mut().events.last().map(String::as_str),
        Some("close 1")
    );
    assert_eq!(hal.board_mut().trace.len(), lines);
    assert_eq!(open(&mut hal, &mut mem, [1, 115_200, 0, 0]), 0);
}
