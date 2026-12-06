//! The guest's UART (`uart.port` index 1) on the ESP32-S3, ESP32-C5 and
//! ESP32-P4: UART1 on two GPIOs from the config slot, receiving through UHCI0
//! into a DMA ring that the port polls (docs/guest-uart-proposal.md §5.3).
//!
//! Each of the three ports includes this file as its own module (`#[path]`);
//! what differs per chip goes through `Chip`.
//!
//! - Transmit: the CPU fills the UART's TX FIFO. `write` returns when every
//!   byte is in the FIFO, `flush` when the shifter is idle.
//! - Receive: UHCI0 moves bytes from the RX FIFO through GDMA channel 0 into
//!   `Ring` (a `DmaRxStreamBuf` of `RING_DESCS` descriptors of `RING_CHUNK`
//!   bytes). A descriptor closes when full or when the line has been idle
//!   for `uart_rx::rx_idle_bits`; only then are its bytes visible, which
//!   bounds how late `read` sees a byte (both bounds are derived in
//!   `uart_rx`; they are the same on the three chips). No
//!   interrupt: the port looks at the ring and the status bits in `take`,
//!   which `Hal` calls at every `read` attempt. The ring relies on the GDMA
//!   writing on while a probe halts the core (docs/verification-report.md §72).
//! - Loss: an RX FIFO overflow, a parity or framing error (UART1 raw status),
//!   the DMA running out of descriptors (GDMA raw status) or, on the P4, a
//!   stalled ring (`StallWatch`). The next `take` discards everything (the
//!   ring, the partly filled descriptor, UHCI and the RX FIFO), restarts the
//!   ring and returns `io` once. Should the ring not start again (esp-hal
//!   refused the transfer), every later `take` tries again and waits as on
//!   a quiet line until it runs; the `take` at which it runs again returns
//!   `io` once more, since what arrived while it was stopped is lost and its
//!   amount unknown.
//! - Received bytes are taken only from the ring, never from the RX FIFO by
//!   the CPU, the path docs/verification-report.md §72 rules out.
//! - The ring is consumed a whole descriptor at a time, into `Running::stage`,
//!   and `take` hands out bytes from there. esp-hal 1.2.2's
//!   `DmaRxStreamBufView::peek` ignores the read offset inside the ring's last
//!   descriptor, so a partial `pop` there returns the descriptor's first bytes
//!   again; with the offset always 0 that path is never taken
//!   (docs/verification-report.md §77).

use core::marker::PhantomData;
use core::mem::MaybeUninit;

use esp_hal::delay::Delay;
use esp_hal::dma::aligned::DmaAlignedMut;
use esp_hal::dma::{DmaDescriptor, DmaRxStreamBuf};
use esp_hal::gpio::AnyPin;
use esp_hal::peripherals::{DMA_CH0, UART1, UHCI0};
use esp_hal::uart::uhci::{self, Uhci, UhciDmaRxTransfer, UhciRx, UhciTx};
use esp_hal::uart::{
    Config as HalUartConfig, DataBits, Parity as HalParity, StopBits as HalStopBits, Uart,
};
use esp_hal::Blocking;
use wasmicon_core::generated::uart::{Parity, StopBits};
use wasmicon_core::generated::ErrorCode;
use wasmicon_port::roles::UartPins;
use wasmicon_port::uart_rx::{rx_idle_bits, StallWatch, RING_CHUNK, RING_DESCS, RING_LEN};
use wasmicon_port::UART_MAX_READ;
use wasmicon_port::{Board, BoardResult, UartConfig, UartTake};

/// What differs per chip: register paths of the PACs and the P4's cache.
pub trait Chip {
    /// Whether the ring needs the stall watchdog (`StallWatch`, on the P4
    /// only; docs/verification-report.md §72).
    const WATCH_STALL: bool;

    /// Latches UART1's configuration registers, on a chip whose UART takes
    /// them through `reg_update` (C5, P4).
    fn sync_uart1();

    /// Reads the raw status of GDMA in-channel 0 and clears its done and EOF
    /// bits: (the DMA ran out of descriptors or met a bad one, it finished a
    /// descriptor since the last call). `dma_rx_status!` on the chip's
    /// register path.
    fn dma_rx_status() -> (bool, bool);

    /// Clears every raw status bit of GDMA in-channel 0. `dma_rx_clear!` on
    /// the chip's register path.
    fn dma_rx_clear();

    /// Writes the data cache back to memory over `len` bytes at `addr`, on a
    /// chip whose internal RAM is cached (P4); nothing elsewhere.
    fn writeback(addr: usize, len: usize);
}

/// The body of `Chip::dma_rx_status` for the interrupt registers of GDMA
/// in-channel 0 at `$int`. Only the path differs per PAC (`ch(0).in_int()` on
/// the S3, `in_int_ch(0)` on the C5 and P4); the fields are the same.
macro_rules! dma_rx_status {
    ($int:expr) => {{
        let int = $int;
        let raw = int.raw().read();
        let stopped = raw.in_dscr_empty().bit_is_set() || raw.in_dscr_err().bit_is_set();
        let done = raw.in_done().bit_is_set() || raw.in_suc_eof().bit_is_set();
        if done {
            int.clr().write(|w| {
                w.in_done().clear_bit_by_one();
                w.in_suc_eof().clear_bit_by_one()
            });
        }
        (stopped, done)
    }};
}
pub(crate) use dma_rx_status;

/// The body of `Chip::dma_rx_clear` for the interrupt registers of GDMA
/// in-channel 0 at `$int` (as `dma_rx_status!`).
macro_rules! dma_rx_clear {
    ($int:expr) => {
        $int.clr().write(|w| {
            w.in_done().clear_bit_by_one();
            w.in_suc_eof().clear_bit_by_one();
            w.in_err_eof().clear_bit_by_one();
            w.in_dscr_err().clear_bit_by_one();
            w.in_dscr_empty().clear_bit_by_one()
        })
    };
}
pub(crate) use dma_rx_clear;

/// The receive ring's memory: the data buffer, then its descriptors.
///
/// 64-byte aligned, with the buffer a multiple of 64 bytes long, so that on
/// the P4 a cache line holds either data or descriptors of this ring and
/// nothing else: invalidating it never drops another static's data.
#[repr(C, align(64))]
pub struct Ring {
    buf: [u8; RING_LEN],
    desc: [DmaDescriptor; RING_DESCS],
}

const _: () = assert!(RING_LEN & 63 == 0);

type Transfer = UhciDmaRxTransfer<'static, Blocking, DmaRxStreamBuf>;

/// Bytes `Running::stage` holds: what is left of one descriptor after a
/// read, plus the next descriptor.
const STAGE: usize = UART_MAX_READ - 1 + RING_CHUNK;

/// A running receive ring.
struct Running {
    transfer: Transfer,
    /// Bytes consumed from the ring since it started, for `StallWatch`.
    taken: u64,
    watch: StallWatch,
    /// Bytes consumed from the ring and not yet handed out: the ring is
    /// consumed whole descriptors at a time (see the module comment).
    stage: [u8; STAGE],
    /// How many bytes at the start of `stage` are valid.
    staged: usize,
}

/// The receive half of an open UART1.
enum Rx {
    Running(Running),
    /// Restarting the ring failed; its memory is back in `Uart1::ring` and
    /// the next `take` tries again.
    Stopped(UhciRx<'static, Blocking>),
}

/// An open UART1.
struct Open {
    tx: UhciTx<'static, Blocking>,
    /// `None` only inside `restart`.
    rx: Option<Rx>,
    pins: UartPins,
}

/// UART1 and its receive ring.
pub struct Uart1<C: Chip> {
    open: Option<Open>,
    /// The ring while no transfer holds it. `None` while one does, or if the
    /// memory was refused at boot.
    ring: Option<DmaRxStreamBuf>,
    chip: PhantomData<C>,
}

impl<C: Chip> Uart1<C> {
    /// Takes the ring's memory and builds the ring. A UART without a ring
    /// (`DmaRxStreamBuf` refused the memory) fails every `open` with `io`.
    pub fn new(mem: &'static mut MaybeUninit<Ring>) -> Self {
        let addr = mem.as_ptr() as usize;
        // The memory may be uninitialized (`.dram2_uninit`): zero all of it,
        // in place, not through a 5.6 KiB value on the stack
        // (docs/decisions.md A-17).
        // SAFETY: `mem` is valid for writes of one `Ring`. All zeros is a
        // valid `Ring`: the buffer is bytes, and a descriptor is a `u32` of
        // flags and two raw pointers, which may be null
        // (`DmaDescriptor::EMPTY` is all zeros too).
        let ring = unsafe {
            core::ptr::write_bytes(mem.as_mut_ptr(), 0, 1);
            mem.assume_init_mut()
        };
        // The zeros above may sit dirty in the P4's cache; written back late
        // they would overwrite what the DMA received.
        C::writeback(addr, core::mem::size_of::<Ring>());
        let buf = DmaAlignedMut::new(&mut ring.buf[..]).ok();
        // SAFETY: `desc` starts 64-byte aligned (it follows `buf`, whose
        // length is a multiple of 64, in a 64-byte aligned `repr(C)` struct),
        // and the cache lines it spans end inside `Ring`, which is padded to
        // its 64-byte alignment. So no line holds anything but this ring's
        // descriptors, and a cache invalidation over them corrupts nothing
        // else. `DmaAlignedMut::new` would refuse it on the P4 only because
        // `RING_DESCS` descriptors are not a multiple of 64 bytes long.
        let desc = unsafe { DmaAlignedMut::new_unchecked(&mut ring.desc[..]) };
        let ring = buf.and_then(|buf| DmaRxStreamBuf::new(desc, buf).ok());
        Uart1 {
            open: None,
            ring,
            chip: PhantomData,
        }
    }

    /// Opens UART1 on `pins` with `config` and starts the receive ring
    /// (`Board::uart_open`, which `Hal` calls only for `UART_GUEST_INDEX`).
    ///
    /// # Errors
    /// `unsupported` without pins or a configuration esp-hal refuses, `io`
    /// when the ring cannot start. `OpenError::pins` names the pins it had connected by
    /// then, for the caller to `release`: `Hal` never closes a UART whose
    /// open failed.
    ///
    /// # Safety
    /// The caller must have exclusive use of UART1, UHCI0, GDMA channel 0 and
    /// the two pins, which must exist on the chip. UART1 must not be open.
    pub unsafe fn open(
        &mut self,
        pins: Option<UartPins>,
        config: UartConfig,
    ) -> Result<(), OpenError> {
        debug_assert!(self.open.is_none());
        let pins = pins.ok_or(ErrorCode::Unsupported)?;
        let ring = self.ring.take().ok_or(ErrorCode::Io)?;
        let hal_config = HalUartConfig::default()
            .with_baudrate(config.baud)
            .with_data_bits(DataBits::_8)
            .with_parity(match config.parity {
                Parity::None => HalParity::None,
                Parity::Even => HalParity::Even,
                Parity::Odd => HalParity::Odd,
            })
            .with_stop_bits(match config.stop_bits {
                StopBits::One => HalStopBits::_1,
                StopBits::Two => HalStopBits::_2,
            });
        // SAFETY: by this function's contract the caller has exclusive use of
        // these peripherals and pins, and the pin numbers exist on the chip
        // (the config slot check keeps them below `gpio_count`, which is at
        // most 55, so they fit a `u8`).
        let (uart1, uhci0, channel, tx, rx) = unsafe {
            (
                UART1::steal(),
                UHCI0::steal(),
                DMA_CH0::steal(),
                AnyPin::steal(pins.tx as u8),
                AnyPin::steal(pins.rx as u8),
            )
        };
        let uart = match Uart::new(uart1, hal_config) {
            Ok(u) => u,
            Err(_) => {
                self.ring = Some(ring);
                return Err(ErrorCode::Unsupported.into());
            }
        };
        // TX first: `with_tx` drives the pin high before it connects it, so
        // with a jumper the RX line is idle when RX is connected.
        let uart = uart.with_tx(tx).with_rx(rx);
        // A frame that a floating RX line started before it was connected
        // ends within 12 bit times (start, 8 data, parity, 2 stop bits); let
        // it end, then drop what it left, so the first `read` sees nothing.
        Delay::new().delay_micros(2 * 12 * 1_000_000 / config.baud + 1);
        reset_rx::<C>();
        // The idle time after which UHCI closes a descriptor, so that a
        // reply shorter than a descriptor becomes visible within a few ms
        // rather than the reset value's 256 bit times (213 ms at 1200 baud).
        let idle = rx_idle_bits(config.baud);
        // SAFETY: `rx_idle_bits` returns at most 256, which fits the 10-bit
        // `RX_IDLE_THRHD` field.
        UART1::regs()
            .idle_conf()
            .modify(|_, w| unsafe { w.rx_idle_thrhd().bits(idle) });
        C::sync_uart1();
        let mut uhci = Uhci::new(uart, uhci0, channel);
        // Both cannot fail: the chunk limit is below 4096, and the second
        // only sets two bits.
        let _ =
            uhci.apply_rx_config(&uhci::RxConfig::default().with_chunk_limit(RING_CHUNK as u16));
        // In esp-hal this is the configuration of the UHCI receive decoder: a
        // descriptor closes on an idle line (`RX_IDLE_THRHD` above) or at the
        // chunk limit.
        let _ = uhci.apply_tx_config(
            &uhci::TxConfig::default()
                .with_idle_eof(true)
                .with_len_eof(true),
        );
        let (rx, tx) = uhci.split();
        C::dma_rx_clear();
        let rx = match rx.read(ring) {
            Ok(transfer) => Some(Rx::Running(Running::new(transfer))),
            Err((_, _, ring)) => {
                self.ring = Some(ring);
                // The halves drop on return, which releases UART1 and UHCI0
                // but leaves the pins as `with_tx` / `with_rx` set them.
                return Err(OpenError {
                    code: ErrorCode::Io,
                    pins: Some(pins),
                });
            }
        };
        self.open = Some(Open { tx, rx, pins });
        Ok(())
    }

    /// Puts every byte of `data` into the TX FIFO. `idle` runs whenever the
    /// FIFO is full (the port moves its USB console on there).
    pub fn write(&mut self, data: &[u8], idle: &mut dyn FnMut()) -> BoardResult<()> {
        let open = self.open.as_mut().ok_or(ErrorCode::InvalidHandle)?;
        let mut rest = data;
        while !rest.is_empty() {
            // esp-hal's `write` spins while the FIFO is full and returns only
            // once it has put a byte in, so a 1024-byte write at 1200 baud
            // would stall the console for 8.5 s. Wait for room here; `write`
            // then puts in what fits without waiting.
            while !open.tx.uart_tx.write_ready() {
                idle();
            }
            let n = open.tx.uart_tx.write(rest).map_err(|_| ErrorCode::Io)?;
            rest = &rest[n..];
        }
        Ok(())
    }

    /// Waits until every byte written so far has left the TX pin. `idle`
    /// runs while the FIFO drains.
    pub fn flush(&mut self, idle: &mut dyn FnMut()) -> BoardResult<()> {
        let open = self.open.as_mut().ok_or(ErrorCode::InvalidHandle)?;
        // The FIFO takes up to 1.3 s to drain at 1200 baud: keep the console
        // moving, then let esp-hal wait for the last byte's stop bits.
        while UART1::regs().status().read().txfifo_cnt().bits() > 0 {
            idle();
        }
        open.tx.uart_tx.flush().map_err(|_| ErrorCode::Io)
    }

    /// Takes `buf.len()` bytes from the ring if that many are there
    /// (`Board::uart_take`). `now_us` is the clock, for the P4's watchdog.
    ///
    /// # Errors
    /// `io` when bytes were lost since the last call: everything received up
    /// to then is discarded and the ring starts over, so the loss is reported
    /// once. A ring that did not start over reports `io` once more when it
    /// finally does, for what it missed while stopped.
    pub fn take(&mut self, buf: &mut [u8], now_us: u64) -> BoardResult<UartTake> {
        let Uart1 { open, ring, .. } = self;
        let open = open.as_mut().ok_or(ErrorCode::InvalidHandle)?;
        if let Some(Rx::Stopped(_)) = open.rx {
            // The ring did not start again after a loss, which `io` already
            // reported. Nothing reaches the ring while it is stopped: the
            // restart drops whatever arrived meanwhile with UHCI and the RX
            // FIFO, and clears the overflow it may have raised. So once the
            // ring runs again, the gap is reported as one `io`, whether or
            // not a byte came. While
            // it stays stopped it reads as a quiet line: `io` at every try
            // would report the one gap again and again.
            restart::<C>(&mut open.rx, ring);
            return match open.rx {
                Some(Rx::Running(_)) => Err(ErrorCode::Io),
                _ => Ok(UartTake::Waiting),
            };
        }
        let Some(Rx::Running(run)) = open.rx.as_mut() else {
            return Ok(UartTake::Waiting);
        };
        // In this order: the ring, the DMA status, the UART's errors.
        // - The ring before the DMA status: a descriptor that finishes
        //   between the two reads raises the status now and shows in the
        //   ring at the next call, which stops the watchdog's clock. The
        //   other order would count it as visible now and as hidden at the
        //   next call.
        // - The ring before the UART's errors: a byte counted in `available`
        //   went through the RX FIFO, and raised its parity, framing or
        //   overflow error there, before the DMA closed its descriptor, so
        //   the error of any byte handed out below is in the status by the
        //   time it is read. The other order would hand out the bytes of a
        //   descriptor that closed between the two reads as good data, and
        //   report their error one `take` late (the RP2350 port reads its
        //   count before `UARTRIS` for the same reason).
        let available = run.transfer.available_bytes();
        let (dma_stopped, dma_done) = C::dma_rx_status();
        let uart_lost = take_uart_errors();
        let stalled = C::WATCH_STALL
            && run
                .watch
                .stalled(now_us, dma_done, run.taken + available as u64);
        if uart_lost || dma_stopped || stalled {
            restart::<C>(&mut open.rx, ring);
            return Err(ErrorCode::Io);
        }
        if run.staged + available < buf.len() {
            return Ok(UartTake::Waiting);
        }
        // Move whole descriptors into `stage` until it holds the read. The
        // read offset in the ring is 0 here, so `peek` starts at a
        // descriptor. It may run on across full descriptors, so each step
        // takes at most `RING_CHUNK` bytes: exactly the first descriptor,
        // whether full or closed early by the idle threshold.
        while run.staged < buf.len() {
            let chunk = run.transfer.peek();
            let k = chunk.len().min(RING_CHUNK);
            if k == 0 {
                break;
            }
            run.stage[run.staged..run.staged + k].copy_from_slice(&chunk[..k]);
            if run.transfer.consume(k) != k {
                break;
            }
            run.staged += k;
            run.taken += k as u64;
        }
        if run.staged < buf.len() {
            // `available_bytes` counted bytes the ring did not hand over:
            // the ring is not what it said, so treat it as a loss.
            restart::<C>(&mut open.rx, ring);
            return Err(ErrorCode::Io);
        }
        let n = buf.len();
        buf.copy_from_slice(&run.stage[..n]);
        run.stage.copy_within(n..run.staged, 0);
        run.staged -= n;
        Ok(UartTake::Taken)
    }

    /// Waits for pending TX bytes, stops the ring and releases UART1.
    /// Returns the two pins, which the caller hands to `release`.
    pub fn close(&mut self, idle: &mut dyn FnMut()) -> Option<UartPins> {
        let _ = self.flush(idle);
        let open = self.open.take()?;
        if let Some(Rx::Running(run)) = open.rx {
            let (_rx, ring) = run.transfer.cancel();
            self.ring = Some(ring);
        }
        // Dropping the halves releases UART1 and UHCI0 and disconnects TX.
        Some(open.pins)
    }
}

/// Discards everything received and starts the ring over: `rx` is the open
/// UART's receive half, `ring` the ring's memory while no transfer holds it.
/// Leaves `rx` `Stopped` if esp-hal refuses the transfer.
fn restart<C: Chip>(rx: &mut Option<Rx>, ring: &mut Option<DmaRxStreamBuf>) {
    let half = match rx.take() {
        Some(Rx::Running(run)) => {
            let (half, buf) = run.transfer.cancel();
            *ring = Some(buf);
            half
        }
        Some(Rx::Stopped(half)) => half,
        None => return,
    };
    // UHCI may hold bytes of a packet it had not handed to the DMA.
    let uhci = UHCI0::regs();
    uhci.conf0().modify(|_, w| w.rx_rst().set_bit());
    uhci.conf0().modify(|_, w| w.rx_rst().clear_bit());
    reset_rx::<C>();
    C::dma_rx_clear();
    *rx = Some(match ring.take() {
        None => Rx::Stopped(half),
        Some(buf) => match half.read(buf) {
            Ok(transfer) => Rx::Running(Running::new(transfer)),
            Err((_, half, buf)) => {
                *ring = Some(buf);
                Rx::Stopped(half)
            }
        },
    });
}

/// Why `Uart1::open` failed.
pub struct OpenError {
    pub code: ErrorCode,
    /// The pins `open` had connected before it failed, if any.
    pub pins: Option<UartPins>,
}

impl From<ErrorCode> for OpenError {
    fn from(code: ErrorCode) -> Self {
        OpenError { code, pins: None }
    }
}

/// Returns the UART's pins to input with no pull (docs/abi-spec.md §5.2)
/// through `Board::gpio_release`, as any released pin. Dropping the driver
/// only disconnects the signals.
pub fn release<B: Board + ?Sized>(board: &mut B, pins: Option<UartPins>) {
    if let Some(pins) = pins {
        board.gpio_release(pins.tx);
        board.gpio_release(pins.rx);
    }
}

impl Running {
    fn new(transfer: Transfer) -> Self {
        Running {
            transfer,
            taken: 0,
            watch: StallWatch::new(),
            stage: [0; STAGE],
            staged: 0,
        }
    }
}

/// Empties UART1's RX FIFO and clears its receive error status.
fn reset_rx<C: Chip>() {
    let r = UART1::regs();
    r.conf0().modify(|_, w| w.rxfifo_rst().set_bit());
    C::sync_uart1();
    r.conf0().modify(|_, w| w.rxfifo_rst().clear_bit());
    C::sync_uart1();
    r.int_clr().write(|w| {
        w.rxfifo_ovf().clear_bit_by_one();
        w.parity_err().clear_bit_by_one();
        w.frm_err().clear_bit_by_one()
    });
}

/// Reads and clears UART1's raw RX FIFO overflow, parity and framing error
/// status. No interrupt is enabled; the raw bits are set regardless.
fn take_uart_errors() -> bool {
    let r = UART1::regs();
    let raw = r.int_raw().read();
    let lost = raw.rxfifo_ovf().bit_is_set()
        || raw.parity_err().bit_is_set()
        || raw.frm_err().bit_is_set();
    if lost {
        r.int_clr().write(|w| {
            w.rxfifo_ovf().clear_bit_by_one();
            w.parity_err().clear_bit_by_one();
            w.frm_err().clear_bit_by_one()
        });
    }
    lost
}
