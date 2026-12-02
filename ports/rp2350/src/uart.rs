//! The guest's UART (`wasmicon:hal/uart` index 1): UART1 and its receive path.
//!
//! - UART1 (PL011) is driven through its registers, like SPI0 and I2C0 in
//!   `board`. Its pins come only from the config slot, where
//!   `roles::Limits::settle` accepted only FUNCSEL UART1 pins (TX GP4/8/20,
//!   RX GP5/9/21; GP24/25 are reserved and the UART-aux pins are refused).
//! - Received bytes go to a 4 KiB ring in .bss through DMA channel `DMA_CH`,
//!   paced by UART1's RX DREQ. No interrupt is enabled: the port looks at the
//!   channel when the guest calls `read` (docs/guest-uart-proposal.md §5.3).
//! - The ring wraps the write address (`RING_SIZE`), so the address cannot
//!   tell a lap. The transfer count does: the channel runs in TRANS_COUNT mode
//!   `TRIGGER_SELF`, which decrements the count and reloads it every `PASS`
//!   bytes without stopping. `ENDLESS` would not do: in that mode the count
//!   does not decrement (rp235x-pac 0.2.0 `ch_trans_count.rs`). The port adds
//!   the change of the count, modulo `PASS`, to a 64-bit total of bytes
//!   written, and compares it with the total it has consumed (`Rx::observe`).
//! - Line errors come from `UARTRIS` (overrun, break, parity, framing), which
//!   stays set until `UARTICR` clears it. `UARTRSR` would not do: it describes
//!   only the character at the top of the FIFO, and the DMA reads only the
//!   data bits of `UARTDR`.

use core::sync::atomic::{Ordering, fence};

use rp235x_hal::pac;
use wasmicon_core::generated::ErrorCode;
use wasmicon_core::generated::uart::{Parity, StopBits};
use wasmicon_port::roles::UartPins;
use wasmicon_port::{BoardResult, UART_BAUD, UartConfig, UartTake};

/// The DMA channel of the receive path. Nothing else in the port uses DMA:
/// UART0, SPI0 and I2C0 are driven by the CPU, and USB has its own DPRAM.
/// Not channel 0, because every channel's `CHAIN_TO` resets to 0, so a
/// channel set up elsewhere without it would retrigger channel 0. Channel 11
/// also exists on the RP2040, which has 12.
pub const DMA_CH: usize = 11;

/// Size of the receive ring, the guest-visible minimum of wit/uart.wit.
const RING: usize = 4096;

/// `RING_SIZE` of the channel: the write address wraps on `1 << RING_BITS`.
const RING_BITS: u8 = 12;
const _: () = assert!(1 << RING_BITS == RING);

/// Bytes per pass of the channel: the count reloads to this after reaching 0.
/// A power of two, so the change of the count is a mask; it fits the 28-bit
/// `COUNT` field. A pass is 22 minutes at 1000000 baud.
const PASS: u32 = 1 << 27;
const _: () = assert!(PASS < 1 << 28);

/// The clock `main` configures for `clk_peri` (`init_clocks_and_plls` with
/// the Pico 2's 12 MHz crystal). Only the checks below use it; `open` takes
/// the frequency the clocks actually report.
const CLK_PERI_HZ: u32 = 150_000_000;

/// The largest baud rate error `open` accepts, in parts per million.
const MAX_ERROR_PPM: u64 = 20_000;

// At 150 MHz both ends of the range divide exactly (divisors 7812.5 and
// 9.375), and the common rates in between are within 0.01 %.
const _: () = assert!(error_ppm(CLK_PERI_HZ, *UART_BAUD.start()) == 0);
const _: () = assert!(error_ppm(CLK_PERI_HZ, *UART_BAUD.end()) == 0);
const _: () = assert!(error_ppm(CLK_PERI_HZ, 9600) == 0);
const _: () = assert!(error_ppm(CLK_PERI_HZ, 115_200) < 100);
const _: () = assert!(error_ppm(CLK_PERI_HZ, 921_600) < 100);

/// Bytes the channel wrote between two reads of its transfer count, `then`
/// and `now`, if fewer than `PASS`. The count falls from `PASS` to 0 and
/// reloads; 0 and `PASS` are the same point, the end of a pass.
const fn passed(then: u32, now: u32) -> u32 {
    then.wrapping_sub(now) & (PASS - 1)
}
const _: () = assert!(passed(PASS, PASS) == 0);
const _: () = assert!(passed(PASS, PASS - 5) == 5);
const _: () = assert!(passed(PASS, 0) == 0);
const _: () = assert!(passed(0, PASS) == 0);
const _: () = assert!(passed(0, PASS - 3) == 3);
const _: () = assert!(passed(2, PASS - 3) == 5);
const _: () = assert!(passed(7, 7) == 0);

/// The receive ring. Aligned to its size, as `RING_SIZE` wraps the write
/// address on that boundary.
#[repr(C, align(4096))]
struct Ring([u8; RING]);
const _: () = assert!(core::mem::align_of::<Ring>() == RING);

/// Written only by DMA channel `DMA_CH`, read only by `Rx::take` with
/// volatile reads; no reference to it is ever formed.
static mut RING_BUF: Ring = Ring([0; RING]);

/// The first byte of the ring.
fn ring() -> *mut u8 {
    core::ptr::addr_of_mut!(RING_BUF).cast::<u8>()
}

/// Picks the PL011 divisors `(ibrd, fbrd)`: the divisor is
/// `clk / (16 * baud)`, `ibrd` its integer part and `fbrd` its fraction in
/// 64ths, rounded to the nearest. The arithmetic is that of rp235x-hal 0.4.0
/// `uart/peripheral.rs` (from the pico-sdk), except that a fraction that
/// rounds up to 64 is carried into `ibrd`: the 6-bit field would drop it.
const fn divisors(clk_hz: u32, baud: u32) -> (u16, u8) {
    // 128 times the divisor.
    let div = (clk_hz as u64 * 8) / baud as u64;
    let mut int = div >> 7;
    let mut frac = (div & 0x7f).div_ceil(2);
    if frac == 64 {
        int += 1;
        frac = 0;
    }
    if int == 0 {
        (1, 0)
    } else if int >= 65535 {
        (65535, 0)
    } else {
        (int as u16, frac as u8)
    }
}

/// The baud rate the divisors give: `4 * clk / (64 * ibrd + fbrd)`.
const fn actual_baud(clk_hz: u32, ibrd: u16, fbrd: u8) -> u64 {
    (4 * clk_hz as u64) / (64 * ibrd as u64 + fbrd as u64)
}

/// The error of the achievable rate against `baud`, in parts per million.
const fn error_ppm(clk_hz: u32, baud: u32) -> u64 {
    let (ibrd, fbrd) = divisors(clk_hz, baud);
    let got = actual_baud(clk_hz, ibrd, fbrd);
    let want = baud as u64;
    let diff = got.abs_diff(want);
    diff * 1_000_000 / want
}

fn uart1() -> pac::UART1 {
    // SAFETY: by the contract of Pico2Board::new, only the board touches
    // UART1, and the board reaches it only through `Rx`.
    unsafe { pac::Peripherals::steal().UART1 }
}

fn dma() -> pac::DMA {
    // SAFETY: by the contract of Pico2Board::new, only the board touches DMA
    // channel `DMA_CH` and its bit of the DMA interrupt registers; `Rx` uses
    // nothing else of the DMA block.
    unsafe { pac::Peripherals::steal().DMA }
}

/// The open guest UART.
pub struct Rx {
    pins: UartPins,
    baud: u32,
    /// Bits per frame: start, eight data, parity, stop.
    frame_bits: u32,
    /// Bytes the guest has consumed since the ring started.
    read: u64,
    /// Bytes the DMA had written since the ring started, at `observe`.
    written: u64,
    /// The channel's transfer count at `observe`.
    count: u32,
    /// When `observe` ran, in microseconds.
    at_us: u64,
}

impl Rx {
    /// Opens UART1 on `pins` with `config` and starts the receive path.
    /// `clk_hz` is `clk_peri`; `now` is the board's microsecond clock.
    ///
    /// # Errors
    /// `unsupported` when `clk_hz` cannot reach the rate within 2 % (never
    /// at the 150 MHz `main` configures).
    pub fn open(
        pins: UartPins,
        config: UartConfig,
        clk_hz: u32,
        now: fn() -> u64,
    ) -> BoardResult<Self> {
        if error_ppm(clk_hz, config.baud) > MAX_ERROR_PPM {
            return Err(ErrorCode::Unsupported);
        }
        let (ibrd, fbrd) = divisors(clk_hz, config.baud);
        let parity = !matches!(config.parity, Parity::None);
        let two = matches!(config.stop_bits, StopBits::Two);
        let frame_bits = 1 + 8 + u32::from(parity) + if two { 2 } else { 1 };

        // SAFETY: by the contract of Pico2Board::new, only the board touches
        // RESETS (its UART1 and DMA bits), IO_BANK0 and PADS_BANK0 of the
        // UART pins, and UART1.
        let p = unsafe { pac::Peripherals::steal() };
        // Pulse UART1's reset, so nothing of an earlier open survives. The
        // DMA block is only released: nothing else uses it, and its other
        // channels are left as they are.
        p.RESETS.reset().modify(|_, w| w.uart1().set_bit());
        p.RESETS
            .reset()
            .modify(|_, w| w.uart1().clear_bit().dma().clear_bit());
        loop {
            let done = p.RESETS.reset_done().read();
            if done.uart1().bit_is_set() && done.dma().bit_is_set() {
                break;
            }
            core::hint::spin_loop();
        }

        let uart = p.UART1;
        uart.uartcr().write(|w| w);
        // SAFETY: `divisors` bounds ibrd to 1..=65535 (the 16-bit BAUD_DIVINT
        // field) and fbrd to 0..=63 (the 6-bit BAUD_DIVFRAC field).
        unsafe {
            uart.uartibrd().write(|w| w.baud_divint().bits(ibrd));
            uart.uartfbrd().write(|w| w.baud_divfrac().bits(fbrd));
        }
        // The write to UARTLCR_H also latches the divisors.
        uart.uartlcr_h().write(|w| {
            w.fen().set_bit();
            // SAFETY: 0b11 fits the 2-bit WLEN field and selects 8 data bits.
            unsafe { w.wlen().bits(0b11) };
            w.pen().bit(parity);
            w.eps().bit(matches!(config.parity, Parity::Even));
            w.stp2().bit(two);
            w
        });
        // The lowest RX level (1/8), and the reset value for TX (1/2). Only
        // the interrupt and the burst request use them; the DMA is paced by
        // the single request.
        // SAFETY: 0b000 and 0b010 fit the 3-bit RXIFLSEL / TXIFLSEL fields.
        uart.uartifls()
            .write(|w| unsafe { w.rxiflsel().bits(0b000).txiflsel().bits(0b010) });
        // Enabled before the pins are connected, so TX idles high the moment
        // it reaches the pad and the peer never sees a falling edge.
        uart.uartcr()
            .write(|w| w.uarten().set_bit().txe().set_bit().rxe().set_bit());

        // The pins passed `roles::Limits::settle`: below 30 and where FUNCSEL
        // puts UART1's TX / RX. As in `board`, `write()` starts from the reset
        // value (ISO=1, PDE=1), so every field is written. RX gets the pull-up
        // so an unconnected line idles high instead of reading as a break.
        for (n, pull_up) in [(pins.tx as usize, false), (pins.rx as usize, true)] {
            p.PADS_BANK0.gpio(n).write(|w| {
                w.ie().set_bit();
                w.od().clear_bit();
                w.pue().bit(pull_up);
                w.pde().clear_bit();
                w.iso().clear_bit();
                w
            });
            p.IO_BANK0.gpio(n).gpio_ctrl().write(|w| w.funcsel().uart());
        }

        // A character the receiver started before RX reached the pad (an
        // unconnected input, a pad still pulled down) ends within a frame.
        // Two frames later `start` drains it and clears its error, so the
        // guest sees neither.
        let settle = 2 * u64::from(frame_bits) * 1_000_000 / u64::from(config.baud) + 1;
        let until = now().saturating_add(settle);
        while now() < until {
            core::hint::spin_loop();
        }

        let mut rx = Rx {
            pins,
            baud: config.baud,
            frame_bits,
            read: 0,
            written: 0,
            count: PASS,
            at_us: 0,
        };
        rx.start(now());
        Ok(rx)
    }

    /// Stops the channel: clears `EN`, then aborts the sequence and waits
    /// until the in-flight transfers are flushed, as `CHAN_ABORT` requires
    /// before the channel is started again.
    fn stop_dma() {
        let dma = dma();
        let mask = 1u32 << DMA_CH;
        // AL1_CTRL is CTRL without the trigger. Only EN changes, so CHAIN_TO
        // keeps pointing at the channel itself.
        dma.ch(DMA_CH)
            .ch_al1_ctrl()
            .modify(|_, w| w.en().clear_bit());
        // SAFETY: DMA_CH < 16, so `mask` is one bit of the 16-bit CHAN_ABORT
        // field.
        dma.chan_abort().write(|w| unsafe { w.bits(mask) });
        while dma.chan_abort().read().bits() & mask != 0 {
            core::hint::spin_loop();
        }
    }

    /// Starts the receive path from an empty ring: stops the channel, drains
    /// the FIFO, clears the line errors, then starts the channel at the start
    /// of the ring. Everything received before is discarded.
    fn start(&mut self, now: u64) {
        let uart = uart1();
        let dma = dma();
        uart.uartdmacr().write(|w| w);
        Self::stop_dma();
        while uart.uartfr().read().rxfe().bit_is_clear() {
            let _ = uart.uartdr().read();
        }
        // SAFETY: 0x7ff sets the 11 defined bits of UARTICR (write 1 to
        // clear); the bits above are reserved and written 0.
        uart.uarticr().write(|w| unsafe { w.bits(0x7ff) });

        let ch = dma.ch(DMA_CH);
        // SAFETY: both are 32-bit bus addresses: UARTDR of UART1 and the
        // ring, a static in SRAM aligned to `RING`, so `RING_SIZE` wraps the
        // write address inside it. PASS < 2^28 fits the 28-bit COUNT field.
        // DMA_CH < 16, so the mask is one bit of the 16-bit INTR field.
        unsafe {
            ch.ch_read_addr()
                .write(|w| w.bits(uart.uartdr().as_ptr() as u32));
            ch.ch_write_addr().write(|w| w.bits(ring() as u32));
            ch.ch_trans_count()
                .write(|w| w.count().bits(PASS).mode().trigger_self());
            dma.intr().write(|w| w.bits(1 << DMA_CH));
        }
        ch.ch_ctrl_trig().write(|w| {
            w.en().set_bit();
            w.data_size().size_byte();
            w.incr_read().clear_bit();
            w.incr_write().set_bit();
            // SAFETY: RING_BITS (12) fits the 4-bit RING_SIZE field.
            unsafe { w.ring_size().bits(RING_BITS) };
            // Wrap the write address, not the read address.
            w.ring_sel().set_bit();
            // SAFETY: DMA_CH < 16 fits the 4-bit CHAIN_TO field; chaining to
            // itself disables chaining.
            unsafe { w.chain_to().bits(DMA_CH as u8) };
            w.treq_sel().uart1_rx();
            // Keep the end-of-pass flag in INTR: `observe` reads it. No
            // interrupt is enabled (INTE0 / INTE1 stay 0), so none fires.
            w.irq_quiet().clear_bit();
            w
        });
        uart.uartdmacr().write(|w| w.rxdmae().set_bit());

        self.read = 0;
        self.written = 0;
        self.count = PASS;
        self.at_us = now;
    }

    /// Brings `written` up to date from the channel's transfer count and
    /// returns it.
    ///
    /// The count falls by one per byte and reloads to `PASS` at 0, so the
    /// bytes since the last look are the drop of the count modulo `PASS`.
    /// That is exact unless `PASS` or more bytes arrived in between, which
    /// takes `PASS` frame times (22 minutes at 1000000 baud). The channel
    /// sets its INTR bit at the end of every pass, and `observe` clears it,
    /// so a pass ended since the last look only when the bit is set. When it
    /// is, and the time since the last look could hold `PASS` bytes, the
    /// count cannot tell how many passes ended.
    ///
    /// # Errors
    /// `io` in that case: bytes may have been lost and nobody can say.
    fn observe(&mut self, now: u64) -> BoardResult<u64> {
        let dma = dma();
        let mask = 1u32 << DMA_CH;
        // The flag before and after the count: a pass that ends while the
        // count is read shows in one of them.
        let before = dma.intr().read().bits() & mask != 0;
        let count = dma.ch(DMA_CH).ch_trans_count().read().count().bits();
        let after = dma.intr().read().bits() & mask != 0;
        let ended = before || after;
        if ended {
            // SAFETY: DMA_CH < 16, so the mask is one bit of the 16-bit INTR
            // field (write 1 to clear).
            dma.intr().write(|w| unsafe { w.bits(mask) });
        }
        // The ring's bytes are read after the count, never before it.
        fence(Ordering::SeqCst);

        // The most bytes the line can carry since the last look, with a
        // frame one bit short so a fast sender is covered.
        let elapsed = now.saturating_sub(self.at_us);
        let most = elapsed.saturating_mul(u64::from(self.baud))
            / (u64::from(self.frame_bits - 1) * 1_000_000);
        if ended && most >= u64::from(PASS) {
            return Err(ErrorCode::Io);
        }
        let delta = passed(self.count, count);
        self.count = count;
        self.at_us = now;
        self.written += u64::from(delta);
        Ok(self.written)
    }

    /// Whether `UARTRIS` holds an overrun, break, parity or framing error.
    fn line_error() -> bool {
        let ris = uart1().uartris().read();
        ris.oeris().bit_is_set()
            || ris.beris().bit_is_set()
            || ris.peris().bit_is_set()
            || ris.feris().bit_is_set()
    }

    /// Takes exactly `buf.len()` bytes if the ring holds that many
    /// (`Board::uart_take`). `now` is the board's microsecond clock.
    ///
    /// # Errors
    /// `io` when bytes were lost since the last call: the writer lapped the
    /// reader (more than `RING` unread bytes), `UARTRIS` holds a line error,
    /// or `observe` cannot count. The ring, the FIFO and the error are then
    /// discarded and the channel starts again, so the loss is reported once.
    pub fn take(&mut self, buf: &mut [u8], now: fn() -> u64) -> BoardResult<UartTake> {
        let lost = self.take_inner(buf, now);
        if lost.is_err() {
            self.start(now());
        }
        lost
    }

    fn take_inner(&mut self, buf: &mut [u8], now: fn() -> u64) -> BoardResult<UartTake> {
        // The count first, then the errors: a byte the count includes entered
        // the FIFO, and raised its error, before the DMA wrote it, so an
        // error of any byte counted here is in UARTRIS by now.
        let written = self.observe(now())?;
        if Self::line_error() {
            return Err(ErrorCode::Io);
        }
        let unread = written - self.read;
        if unread > RING as u64 {
            return Err(ErrorCode::Io);
        }
        let len = buf.len();
        if unread < len as u64 {
            return Ok(UartTake::Waiting(unread as usize));
        }
        let ring = ring();
        let start = self.read as usize % RING;
        for (i, byte) in buf.iter_mut().enumerate() {
            // SAFETY: the offset is below RING, so the read stays inside the
            // static ring. It is volatile and through a raw pointer because
            // the DMA writes the ring concurrently; whether this byte was
            // overwritten meanwhile is checked below.
            *byte = unsafe { ring.add((start + i) % RING).read_volatile() };
        }
        // The writer may have lapped the reader during the copy: the bytes
        // are good only if it still has not.
        fence(Ordering::SeqCst);
        let written = self.observe(now())?;
        if written - self.read > RING as u64 {
            return Err(ErrorCode::Io);
        }
        self.read += len as u64;
        Ok(UartTake::Taken)
    }

    /// Sends `data`, returning once every byte is in the TX FIFO. There is
    /// no flow control, so the FIFO always drains at the line rate.
    pub fn write(&mut self, data: &[u8]) {
        let uart = uart1();
        for &b in data {
            while uart.uartfr().read().txff().bit_is_set() {
                core::hint::spin_loop();
            }
            // SAFETY: b is a u8, so it fits the 8-bit DATA field.
            uart.uartdr().write(|w| unsafe { w.data().bits(b) });
        }
    }

    /// Waits until every byte written has left the TX pin. `BUSY` stays set
    /// until the TX FIFO is empty and the last byte, stop bits included, has
    /// left the shift register (rp235x-pac 0.2.0 `uartfr.rs`).
    pub fn flush(&mut self) {
        let uart = uart1();
        while uart.uartfr().read().busy().bit_is_set() {
            core::hint::spin_loop();
        }
    }

    /// Flushes, stops the channel and UART1, and returns the pins so the
    /// board can return them to input with no pull.
    pub fn close(mut self) -> UartPins {
        self.flush();
        let uart = uart1();
        uart.uartdmacr().write(|w| w);
        Self::stop_dma();
        uart.uartcr().write(|w| w);
        // SAFETY: 0x7ff sets the 11 defined bits of UARTICR (write 1 to
        // clear). DMA_CH < 16, so the mask is one bit of the 16-bit INTR
        // field (write 1 to clear).
        unsafe {
            uart.uarticr().write(|w| w.bits(0x7ff));
            dma().intr().write(|w| w.bits(1 << DMA_CH));
        }
        self.pins
    }
}
