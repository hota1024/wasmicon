//! Mock board for the PC.
//!
//! The shared part of the HAL (import resolution, handle table, status, trace
//! formatting) is in `wasmicon-port`. This file implements only the
//! board-specific operations. Keeping the same shape as the board ports
//! guarantees that the trace format matches (docs/abi-spec.md §9).

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use wasmicon_core::generated::ErrorCode;
use wasmicon_core::generated::gpio::{Level, PinMode};
use wasmicon_core::generated::i2c::Speed;
use wasmicon_core::generated::spi::Mode as SpiMode;
use wasmicon_port::roles::UartPins;
use wasmicon_port::{Board, BoardResult, Rect, UartConfig, UartTake};

/// Number of GPIOs on the mock board.
const NUM_GPIO: usize = 48;

/// Role name -> GPIO number table of the mock board. Unlike a board, the host
/// has no flash, so the table lives here (`profile::HOST.roles`,
/// docs/app-workflow.md §3.9).
const ROLES: &[(&str, u32)] = wasmicon_port::profile::HOST.roles;

// Check at compile time that the numbers can be opened on this mock, as the
// board ports do (moving the table to the profile separated it from NUM_GPIO;
// this ties them back together). The mock has no reserved pins.
const _: () = wasmicon_port::profile::assert_roles_openable(ROLES, NUM_GPIO as u32, &[]);

/// Size of the mock display: the ILI9341's landscape size, so a display app
/// traced on the host compares with the evaluation boards (docs/device-layer.md §5.2).
pub const MOCK_DISPLAY: (u32, u32) = (320, 240);

/// The visible picture of a display, one RGB565 value per pixel, row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u16>,
}

/// One output on the mock's GPIO or SPI, recorded with `with_bus_log`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BusEvent {
    /// A GPIO driven to a level (`true` = high).
    Gpio(u32, bool),
    /// Bytes written to an SPI bus.
    Spi(u32, Vec<u8>),
}

/// What the mock touch panel reports: entry N is the points of the Nth
/// `touch.panel.read`, as `(x, y)` in display pixels
/// (docs/device-layer.md §11.4). Reads past the end report no touch.
pub type TouchScript = Vec<Vec<(u16, u16)>>;

/// The mock touch panel: replays a script, one entry per read, so a run
/// repeats exactly and a hardware trace replays (docs/device-layer.md §11.5).
struct MockTouch {
    script: TouchScript,
    pos: usize,
}

/// Bytes the loopback UART holds before it overruns: the 4 KiB a board's
/// receive ring holds (docs/decisions.md A-19), so a loopback app that
/// overruns a board overruns here too.
pub const UART_BUFFER: usize = 4096;

/// One line of a UART replay: what the Nth `uart.port.read` that reached the
/// board returned there (`wasmicon trace replay --uart`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UartReply {
    /// The bytes of a successful read.
    Bytes(Vec<u8>),
    /// The read timed out.
    Timeout,
    /// Received bytes were lost.
    Io,
}

/// Where the guest's `console.write` bytes go besides `HostBoard::console_output`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConsoleEcho {
    /// To stdout, as a terminal shows a board's console.
    Stdout,
    /// To stderr, so stdout stays the trace (`wasmicon run --trace`): raw
    /// guest bytes beside a trace could read as trace lines
    /// (docs/console-proposal.md §3.3).
    Stderr,
    /// Only to `console_output`, which records the bytes only in this mode.
    /// The default, for tests: their output stays out of the terminal.
    #[default]
    Quiet,
}

/// What `console.read` reads on the host (docs/console-proposal.md §3.4).
#[derive(Clone, Debug, Default)]
pub enum ConsoleInput {
    /// Nothing is typed: every read times out at once.
    #[default]
    Nothing,
    /// The process's stdin, read by a thread started when the app imports
    /// `console.read`. A read waits for bytes while stdin is open, and times
    /// out at once after its end.
    Stdin,
    /// A board's reads, one reply per read (`wasmicon trace replay
    /// --console`); `UartReply::Io` never occurs.
    Replay(Vec<UartReply>),
}

/// The console input as the board holds it.
enum ConsoleIn {
    Nothing,
    /// Stdin not started yet (the app does not import `read`).
    StdinIdle,
    /// Bytes from the stdin thread, and whether stdin has ended.
    Stdin(Arc<Mutex<(VecDeque<u8>, bool)>>),
    Replay {
        replies: Vec<UartReply>,
        pos: usize,
        exhausted: bool,
    },
}

/// The mock UART behind index 1.
enum MockUart {
    /// What the guest writes comes back on its RX, as with a TX-RX jumper.
    Loopback {
        rx: VecDeque<u8>,
        /// Bytes were lost to an overrun since the last read.
        lost: bool,
    },
    /// Each read gets the next line of a board's reads.
    Replay {
        replies: Vec<UartReply>,
        pos: usize,
        /// The warning that the replay ran out was printed.
        exhausted: bool,
    },
}

/// The mock display backend (docs/device-layer.md §5.3).
///
/// It keeps what was drawn apart from what is visible, and only `present`
/// copies one to the other. A guest that never calls `present` shows nothing
/// here, as it may on a frame buffer backend, so the portability bug shows
/// on the host first (docs/decisions.md P-13).
struct MockDisplay {
    drawn: Frame,
    visible: Frame,
}

impl MockDisplay {
    fn new((width, height): (u32, u32)) -> Self {
        let blank = Frame {
            width,
            height,
            pixels: vec![0; (width * height) as usize],
        };
        MockDisplay {
            drawn: blank.clone(),
            visible: blank,
        }
    }

    /// Calls `put(offset, i)` for the `i`-th pixel of `r`, row by row.
    fn each(&mut self, r: Rect, mut put: impl FnMut(&mut u16, usize)) {
        let width = self.drawn.width as usize;
        let mut i = 0;
        for y in r.y..r.y + r.h {
            let row = y as usize * width;
            for x in r.x..r.x + r.w {
                put(&mut self.drawn.pixels[row + x as usize], i);
                i += 1;
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct PinState {
    configured: bool,
    mode: u32,
    level: u32,
}

/// Mock board on the PC. No peripherals are attached.
///
/// I2C replays recorded responses in order (`WASMICON_I2C_REPLAY`) so that a
/// guest can run to completion without the real sensor.
pub struct HostBoard {
    pins: [PinState; NUM_GPIO],
    start: Instant,
    trace: String,
    /// Responses returned to reads, in order. Empty means `Nack`.
    i2c_replay: Vec<Vec<u8>>,
    replay_pos: usize,
    /// Makes SPI return `unsupported`, as a port without SPI does (rp2040), to
    /// test the failure path.
    spi_unsupported: bool,
    /// The assets slot image (`crate::assets::image`), what a board has in
    /// flash. Empty means no assets.
    assets: Vec<u8>,
    /// `None` mirrors a firmware without a display (`with_display(false)`).
    display: Option<MockDisplay>,
    /// `None` mirrors a firmware without touch (`with_touch(false)`).
    touch: Option<MockTouch>,
    /// GPIO and SPI output, when recording (`with_bus_log`).
    bus_log: Option<Vec<BusEvent>>,
    /// `uart.port` index 1.
    uart: MockUart,
    /// Every byte of `console.write`, in order.
    console_out: Vec<u8>,
    console_echo: ConsoleEcho,
    console_in: ConsoleIn,
}

impl HostBoard {
    #[must_use]
    pub fn new() -> Self {
        HostBoard {
            pins: [PinState::default(); NUM_GPIO],
            start: Instant::now(),
            trace: String::new(),
            i2c_replay: Vec::new(),
            replay_pos: 0,
            spi_unsupported: false,
            assets: Vec::new(),
            display: Some(MockDisplay::new(MOCK_DISPLAY)),
            touch: Some(MockTouch {
                script: Vec::new(),
                pos: 0,
            }),
            bus_log: None,
            uart: MockUart::Loopback {
                rx: VecDeque::new(),
                lost: false,
            },
            console_out: Vec::new(),
            console_echo: ConsoleEcho::Quiet,
            console_in: ConsoleIn::Nothing,
        }
    }

    /// Where `console.write` bytes go besides `console_output`.
    #[must_use]
    pub fn with_console_echo(mut self, echo: ConsoleEcho) -> Self {
        self.console_echo = echo;
        self
    }

    /// What `console.read` reads.
    #[must_use]
    pub fn with_console_input(mut self, input: ConsoleInput) -> Self {
        self.console_in = match input {
            ConsoleInput::Nothing => ConsoleIn::Nothing,
            ConsoleInput::Stdin => ConsoleIn::StdinIdle,
            ConsoleInput::Replay(replies) => ConsoleIn::Replay {
                replies,
                pos: 0,
                exhausted: false,
            },
        };
        self
    }

    /// Every byte the guest wrote to the console, with `ConsoleEcho::Quiet`.
    #[must_use]
    pub fn console_output(&self) -> &[u8] {
        &self.console_out
    }

    /// Makes `uart.port` index 1 answer each read with the next reply instead
    /// of looping its writes back (`wasmicon run --uart-replay`). `None`
    /// keeps the loopback.
    #[must_use]
    pub fn with_uart_replay(mut self, replay: Option<Vec<UartReply>>) -> Self {
        self.uart = match replay {
            Some(replies) => MockUart::Replay {
                replies,
                pos: 0,
                exhausted: false,
            },
            None => MockUart::Loopback {
                rx: VecDeque::new(),
                lost: false,
            },
        };
        self
    }

    /// Records every GPIO write and SPI write, so a test can decode what a
    /// device backend sent (an ILI9341, for instance).
    #[must_use]
    pub fn with_bus_log(mut self, yes: bool) -> Self {
        self.bus_log = yes.then(Vec::new);
        self
    }

    /// The recorded GPIO and SPI output (empty when not recording).
    #[must_use]
    pub fn bus_log(&self) -> &[BusEvent] {
        self.bus_log.as_deref().unwrap_or_default()
    }

    /// Removes the display, as on a firmware without one: the display imports
    /// then do not link (`wasmicon check` runs board profiles this way).
    #[must_use]
    pub fn with_display(mut self, yes: bool) -> Self {
        self.display = yes.then(|| MockDisplay::new(MOCK_DISPLAY));
        self
    }

    /// Gives the mock display another size, to see how an app lays out on,
    /// say, the Tab5's 720x1280 panel. Traces then differ from the 320x240
    /// ones (docs/device-layer.md §7).
    #[must_use]
    pub fn with_display_size(mut self, size: (u32, u32)) -> Self {
        if self.display.is_some() {
            self.display = Some(MockDisplay::new(size));
        }
        self
    }

    /// Removes the touch panel, as on a firmware without touch: the touch
    /// imports then do not link.
    #[must_use]
    pub fn with_touch(mut self, yes: bool) -> Self {
        self.touch = yes.then(|| MockTouch {
            script: Vec::new(),
            pos: 0,
        });
        self
    }

    /// Sets what the touch panel reports, one entry per read.
    #[must_use]
    pub fn with_touch_script(mut self, script: TouchScript) -> Self {
        if let Some(t) = &mut self.touch {
            *t = MockTouch { script, pos: 0 };
        }
        self
    }

    /// The visible picture: what the guest drew up to its last `present`.
    #[must_use]
    pub fn frame(&self) -> Option<&Frame> {
        self.display.as_ref().map(|d| &d.visible)
    }

    /// Sets the assets slot image (built by `crate::assets::image`).
    #[must_use]
    pub fn with_assets(mut self, image: Vec<u8>) -> Self {
        self.assets = image;
        self
    }

    /// Makes SPI return `unsupported` (for testing the failure path).
    #[must_use]
    pub fn with_spi_unsupported(mut self, yes: bool) -> Self {
        self.spi_unsupported = yes;
        self
    }

    /// Sets the recorded I2C responses.
    #[must_use]
    pub fn with_i2c_replay(mut self, replay: Vec<Vec<u8>>) -> Self {
        self.i2c_replay = replay;
        self
    }

    /// The trace collected so far.
    #[must_use]
    pub fn trace_output(&self) -> &str {
        &self.trace
    }
}

impl Default for HostBoard {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether the mode is an output (`Output` or `OutputOpenDrain`).
fn is_output(mode: u32) -> bool {
    mode >= PinMode::Output as u32
}

/// The mock's wiring table, for `Hal::with_roles`.
///
/// # Panics
/// When `profile::HOST.roles` fails the check (the same condition as the
/// compile-time `assert_roles_openable`, so it does not happen in practice).
#[must_use]
pub fn host_roles() -> wasmicon_port::roles::RoleMap {
    let limits = wasmicon_port::roles::Limits::of(&wasmicon_port::profile::HOST);
    match wasmicon_port::roles::from_table(ROLES, &limits) {
        Ok(map) => map,
        Err(e) => panic!("profile::HOST.roles is invalid: {}", e.reason()),
    }
}

impl Board for HostBoard {
    fn gpio_count(&self) -> u32 {
        NUM_GPIO as u32
    }

    fn gpio_configure(&mut self, index: u32, mode: PinMode) -> BoardResult<()> {
        let p = self
            .pins
            .get_mut(index as usize)
            .ok_or(ErrorCode::InvalidArgument)?;
        p.configured = true;
        p.mode = mode as u32;
        Ok(())
    }

    fn gpio_write(&mut self, index: u32, level: Level) -> BoardResult<()> {
        let p = self
            .pins
            .get_mut(index as usize)
            .ok_or(ErrorCode::InvalidArgument)?;
        if !is_output(p.mode) {
            return Err(ErrorCode::InvalidArgument);
        }
        p.level = level as u32;
        if let Some(log) = &mut self.bus_log {
            log.push(BusEvent::Gpio(index, level == Level::High));
        }
        Ok(())
    }

    fn gpio_read(&mut self, index: u32) -> BoardResult<Level> {
        let p = self
            .pins
            .get(index as usize)
            .ok_or(ErrorCode::InvalidArgument)?;
        Level::from_u32(p.level).ok_or(ErrorCode::Io)
    }

    fn gpio_release(&mut self, index: u32) {
        if let Some(p) = self.pins.get_mut(index as usize) {
            *p = PinState::default();
        }
    }

    // --- I2C / SPI: no device is attached to the mock ---

    fn i2c_open(&mut self, _index: u32, _speed: Speed) -> BoardResult<()> {
        Ok(())
    }

    fn i2c_write(&mut self, _index: u32, _address: u16, _data: &[u8]) -> BoardResult<()> {
        // With recorded responses, writes are accepted (measurement commands and so on).
        if self.i2c_replay.is_empty() {
            return Err(ErrorCode::Nack);
        }
        Ok(())
    }

    fn i2c_read(&mut self, _index: u32, _address: u16, buf: &mut [u8]) -> BoardResult<usize> {
        let Some(resp) = self.i2c_replay.get(self.replay_pos) else {
            return Err(ErrorCode::Nack);
        };
        // A short response is not consumed, so a retry fails the same way.
        if resp.len() < buf.len() {
            return Err(ErrorCode::Io);
        }
        self.replay_pos += 1;
        let n = buf.len();
        buf.copy_from_slice(&resp[..n]);
        Ok(n)
    }

    fn i2c_write_read(
        &mut self,
        index: u32,
        address: u16,
        _data: &[u8],
        buf: &mut [u8],
    ) -> BoardResult<usize> {
        self.i2c_read(index, address, buf)
    }

    fn i2c_close(&mut self, _index: u32) {}

    fn spi_open(&mut self, _index: u32, _frequency_hz: u32, _mode: SpiMode) -> BoardResult<()> {
        if self.spi_unsupported {
            return Err(ErrorCode::Unsupported);
        }
        Ok(())
    }

    fn spi_write(&mut self, index: u32, data: &[u8]) -> BoardResult<()> {
        if self.spi_unsupported {
            return Err(ErrorCode::Unsupported);
        }
        if let Some(log) = &mut self.bus_log {
            log.push(BusEvent::Spi(index, data.to_vec()));
        }
        Ok(())
    }

    fn spi_transfer(&mut self, _index: u32, data: &[u8], buf: &mut [u8]) -> BoardResult<usize> {
        // MISO reads 0.
        let n = data.len().min(buf.len());
        buf[..n].fill(0);
        Ok(n)
    }

    fn spi_close(&mut self, _index: u32) {}

    // --- assets: the slot image in memory ---

    fn assets_read(&mut self, offset: u32, buf: &mut [u8]) -> BoardResult<()> {
        let at = offset as usize;
        let src = at
            .checked_add(buf.len())
            .and_then(|end| self.assets.get(at..end))
            .ok_or(ErrorCode::Io)?;
        buf.copy_from_slice(src);
        Ok(())
    }

    // --- time ---

    fn display_supported(&self) -> bool {
        self.display.is_some()
    }

    fn display_size(&self, index: u32) -> Option<(u32, u32)> {
        let d = self.display.as_ref().filter(|_| index == 0)?;
        Some((d.drawn.width, d.drawn.height))
    }

    fn display_fill_rect(&mut self, _index: u32, rect: Rect, color: u16) -> BoardResult<()> {
        let d = self.display.as_mut().ok_or(ErrorCode::Unsupported)?;
        d.each(rect, |p, _| *p = color);
        Ok(())
    }

    fn display_write_rect(&mut self, _index: u32, rect: Rect, pixels: &[u8]) -> BoardResult<()> {
        let d = self.display.as_mut().ok_or(ErrorCode::Unsupported)?;
        // High byte first (docs/device-layer.md §4).
        d.each(rect, |p, i| {
            *p = u16::from_be_bytes([pixels[2 * i], pixels[2 * i + 1]])
        });
        Ok(())
    }

    fn display_present(&mut self, _index: u32) -> BoardResult<()> {
        let d = self.display.as_mut().ok_or(ErrorCode::Unsupported)?;
        d.visible.pixels.copy_from_slice(&d.drawn.pixels);
        Ok(())
    }

    fn touch_supported(&self) -> bool {
        self.touch.is_some()
    }

    fn touch_present(&self, index: u32) -> bool {
        self.touch.is_some() && index == 0
    }

    fn touch_read(&mut self, _index: u32, buf: &mut [u8]) -> BoardResult<usize> {
        let t = self.touch.as_mut().ok_or(ErrorCode::Unsupported)?;
        let points = t.script.get(t.pos).map_or(&[][..], Vec::as_slice);
        t.pos += 1;
        // Fewer points than the entry has when the guest asked for fewer.
        let n = points.len().min(buf.len() / 4);
        for (&(x, y), out) in points.iter().zip(buf.chunks_exact_mut(4)).take(n) {
            out[..2].copy_from_slice(&x.to_be_bytes());
            out[2..].copy_from_slice(&y.to_be_bytes());
        }
        Ok(n)
    }

    // --- UART: a loopback, or a replay of a board's reads ---

    fn uart_needs_pins(&self) -> bool {
        // The mock has no pins, and refuses a `[board.host.uart.1]` table.
        false
    }

    fn uart_open(
        &mut self,
        _index: u32,
        _pins: Option<UartPins>,
        _config: UartConfig,
    ) -> BoardResult<()> {
        // Bytes received before `open` are discarded (wit/uart.wit).
        if let MockUart::Loopback { rx, lost } = &mut self.uart {
            rx.clear();
            *lost = false;
        }
        Ok(())
    }

    fn uart_write(&mut self, _index: u32, data: &[u8]) -> BoardResult<()> {
        // A replay discards writes: only reads are recorded.
        if let MockUart::Loopback { rx, lost } = &mut self.uart {
            for &b in data {
                if rx.len() < UART_BUFFER {
                    rx.push_back(b);
                } else {
                    *lost = true;
                }
            }
        }
        Ok(())
    }

    fn uart_flush(&mut self, _index: u32) -> BoardResult<()> {
        Ok(())
    }

    fn uart_take(&mut self, _index: u32, buf: &mut [u8]) -> BoardResult<UartTake> {
        // Nothing arrives later on the mock, so a read that cannot be served
        // now is `Never`: the host does not wait out the timeout.
        match &mut self.uart {
            MockUart::Loopback { rx, lost } => {
                if *lost {
                    // As a board: everything buffered up to the loss goes,
                    // and the loss is reported once.
                    rx.clear();
                    *lost = false;
                    return Err(ErrorCode::Io);
                }
                if rx.len() < buf.len() {
                    return Ok(UartTake::Never);
                }
                let n = buf.len();
                for (b, v) in buf.iter_mut().zip(rx.drain(..n)) {
                    *b = v;
                }
                Ok(UartTake::Taken)
            }
            MockUart::Replay {
                replies,
                pos,
                exhausted,
            } => {
                // Every read that reaches the mock takes one line, so the
                // read's number is the line's.
                let read = *pos + 1;
                let Some(reply) = replies.get(*pos) else {
                    // Still `timeout` (docs/app-workflow.md §4.2), but said
                    // once: a real timeout of the board looks the same.
                    if !*exhausted {
                        *exhausted = true;
                        eprintln!(
                            "wasmicon: uart replay ran out at read {read} ({} lines); \
                             this and every later read is timeout",
                            replies.len()
                        );
                    }
                    return Ok(UartTake::Never);
                };
                *pos += 1;
                match reply {
                    // A line of another length is consumed and reported as
                    // `io` once, as the WIT reports a loss: the replay and
                    // the guest are out of step, and the next read gets the
                    // next line instead of failing for ever.
                    UartReply::Bytes(b) if b.len() != buf.len() => {
                        eprintln!(
                            "wasmicon: uart replay read {read} asks for {} bytes, its line \
                             has {}; replying io",
                            buf.len(),
                            b.len()
                        );
                        Err(ErrorCode::Io)
                    }
                    UartReply::Bytes(b) => {
                        buf.copy_from_slice(b);
                        Ok(UartTake::Taken)
                    }
                    UartReply::Timeout => Ok(UartTake::Never),
                    UartReply::Io => Err(ErrorCode::Io),
                }
            }
        }
    }

    fn uart_close(&mut self, _index: u32) {
        if let MockUart::Loopback { rx, lost } = &mut self.uart {
            rx.clear();
            *lost = false;
        }
    }

    fn now_us(&mut self) -> u64 {
        self.start.elapsed().as_micros() as u64
    }

    fn sleep_ms(&mut self, ms: u32) {
        std::thread::sleep(std::time::Duration::from_millis(u64::from(ms)));
    }

    fn sleep_us(&mut self, us: u32) {
        std::thread::sleep(std::time::Duration::from_micros(u64::from(us)));
    }

    // --- output ---

    fn console_write(&mut self, data: &[u8]) {
        // Recorded only where nothing else shows it: a long `wasmicon run`
        // to stdout would otherwise keep every byte in memory.
        if self.console_echo == ConsoleEcho::Quiet {
            self.console_out.extend_from_slice(data);
        }
        // A closed stdout or stderr is no reason to stop the guest: a board
        // drops what no PC reads, too.
        let _ = match self.console_echo {
            ConsoleEcho::Stdout => {
                let mut out = std::io::stdout().lock();
                out.write_all(data).and_then(|()| out.flush())
            }
            ConsoleEcho::Stderr => std::io::stderr().lock().write_all(data),
            ConsoleEcho::Quiet => Ok(()),
        };
    }

    fn console_keep_input(&mut self) {
        if !matches!(self.console_in, ConsoleIn::StdinIdle) {
            return;
        }
        let shared = Arc::new(Mutex::new((VecDeque::new(), false)));
        let feed = Arc::clone(&shared);
        // Detached: it blocks in `read` until stdin ends or the process
        // exits.
        std::thread::spawn(move || {
            let mut stdin = std::io::stdin().lock();
            let mut buf = [0u8; 256];
            loop {
                let n = stdin.read(&mut buf).unwrap_or(0);
                let Ok(mut q) = feed.lock() else { return };
                if n == 0 {
                    q.1 = true;
                    return;
                }
                q.0.extend(&buf[..n]);
            }
        });
        self.console_in = ConsoleIn::Stdin(shared);
    }

    fn console_take(&mut self, buf: &mut [u8]) -> UartTake {
        match &mut self.console_in {
            ConsoleIn::Nothing | ConsoleIn::StdinIdle => UartTake::Never,
            ConsoleIn::Stdin(shared) => {
                let Ok(mut q) = shared.lock() else {
                    return UartTake::Never;
                };
                let (bytes, ended) = &mut *q;
                let n = buf.len();
                if bytes.len() >= n {
                    for (b, v) in buf.iter_mut().zip(bytes.drain(..n)) {
                        *b = v;
                    }
                    UartTake::Taken
                } else if *ended {
                    UartTake::Never
                } else {
                    UartTake::Waiting
                }
            }
            ConsoleIn::Replay {
                replies,
                pos,
                exhausted,
            } => {
                let read = *pos + 1;
                let Some(reply) = replies.get(*pos) else {
                    if !*exhausted {
                        *exhausted = true;
                        eprintln!(
                            "wasmicon: console replay ran out at read {read} ({} lines); \
                             this and every later read is timeout",
                            replies.len()
                        );
                    }
                    return UartTake::Never;
                };
                *pos += 1;
                match reply {
                    UartReply::Bytes(b) if b.len() == buf.len() => {
                        buf.copy_from_slice(b);
                        UartTake::Taken
                    }
                    // The console has no `io`: a line of another length is
                    // consumed and read as a timeout, so the next read gets
                    // the next line.
                    UartReply::Bytes(b) => {
                        eprintln!(
                            "wasmicon: console replay read {read} asks for {} bytes, its line \
                             has {}; replying timeout",
                            buf.len(),
                            b.len()
                        );
                        UartTake::Never
                    }
                    UartReply::Timeout | UartReply::Io => UartTake::Never,
                }
            }
        }
    }

    fn trace(&mut self, line: &[u8]) {
        self.trace.push_str(&String::from_utf8_lossy(line));
        self.trace.push('\n');
    }
}
