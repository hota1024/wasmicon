//! Throwaway hardware spike for the guest UART proposal, stage 0
//! (docs/guest-uart-proposal.md on the branch docs/guest-uart-proposal,
//! sections 5.6 and 7). Not product code.
//!
//! UART1 runs in loopback: the UART's own CONF0 `loopback` bit with no pins
//! (C5, P4), or TX and RX on one pad through the GPIO matrix where the port
//! names a pin (S3, whose CONF0 loopback delivered nothing). Its TX is fed by UHCI0 from a `DmaLoopBuf`: one self-linked descriptor
//! over a buffer of the bytes 0..=255 repeated, so the sender needs no CPU
//! and keeps the line busy while a probe halts the core. The receive side
//! alternates every `PHASE_S` seconds between the CPU reading the RX FIFO
//! (`fifo`) and UHCI0 writing into a `DmaRxStreamBuf` that the CPU drains
//! (`dma`). Once a second it prints a firmware line:
//!
//! `spike m=<f|d> b=<baud> t=<s> us=<window> rx=<bytes> g=<gaps>
//! l=<lost mod 256> o=<ovf> st=<stall> h=<halts> mg=<maxgap us> rg=<n>
//! f=<expected>><got>`
//!
//! - `rx` and `us`: bytes received in the window and its length. With the
//!   sender running throughout, rx/us is the line rate; a drop against the
//!   no-probe windows means bytes were lost or the sender stopped too.
//! - `g` (gaps): breaks in the byte counter; `l`: the bytes those breaks
//!   skipped, modulo 256 per break (a break of 256 or more undercounts);
//!   `f`: the first break of the window, expected and received byte.
//! - `o` (ovf): UART RX FIFO overflows seen (fifo: read errors; dma: polls
//!   that found the raw bit set, so only zero or not is meaningful).
//! - `st` (stall): DMA receive restarts after 30 ms with no byte (the ring ran
//!   full and the DMA stopped).
//! - `h` / `mg` (halts, longest interval): poll-loop intervals over 200 us
//!   and the longest, as in docs/verification-report.md §66.
//! - `rg`: gaps found right after the previous report line (the line's own
//!   UART0 write stalls the loop for about a millisecond).

use core::fmt::Write as _;

use esp_hal::dma::aligned::DmaAlignedMut;
use esp_hal::dma::{DmaDescriptor, DmaLoopBuf, DmaRxStreamBuf};
use esp_hal::peripherals::{UART1, UHCI0};
use esp_hal::uart::uhci::{self, Uhci, UhciDmaChannel};
use esp_hal::uart::{Config as UartConfig, Uart};
use wasmicon_port::serial::{LineKind, Serial};

/// Baud rate, fixed per build: `SPIKE_BAUD=921600 cargo build ...`.
const BAUD: u32 = match option_env!("SPIKE_BAUD") {
    Some(s) => parse_u32(s),
    None => 115_200,
};

const fn parse_u32(s: &str) -> u32 {
    let b = s.as_bytes();
    let mut i = 0;
    let mut v = 0u32;
    while i < b.len() {
        v = v * 10 + (b[i] - b'0') as u32;
        i += 1;
    }
    v
}

/// Seconds per receive mode before switching to the other.
const PHASE_S: u32 = 15;
const RX_DESCS: usize = 32;
const RX_LEN: usize = 4096;
/// A multiple of 256 so the counter runs on across the loop's wrap, and of
/// 64 for the P4's cache-line alignment.
const TX_LEN: usize = 3840;

/// Everything the DMA touches, in one block. The port places it (dram2 on
/// the S3 and C5, docs/decisions.md A-17; a plain static on the P4). Each
/// field's size is a multiple of 64, so each stays 64-aligned.
#[repr(C, align(64))]
pub struct SpikeMem {
    rx_desc: [DmaDescriptor; RX_DESCS],
    tx_desc: [DmaDescriptor; 16],
    rx_buf: [u8; RX_LEN],
    tx_buf: [u8; TX_LEN],
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Fifo,
    Dma,
}

#[derive(Default)]
struct Stats {
    rx: u64,
    gaps: u32,
    lostm: u64,
    ovf: u32,
    stall: u32,
    halts: u32,
    maxgap: u64,
    rg: u32,
    /// First break of the window: expected, got, index in the chunk, chunk
    /// length.
    first: Option<(u8, u8, u16, u16)>,
}

struct Checker {
    expect: Option<u8>,
}

impl Checker {
    fn feed(&mut self, s: &mut Stats, bytes: &[u8]) {
        for (i, &x) in bytes.iter().enumerate() {
            if let Some(e) = self.expect {
                if x != e {
                    if s.first.is_none() {
                        s.first = Some((e, x, i as u16, bytes.len() as u16));
                    }
                    s.gaps += 1;
                    s.lostm += u64::from(x.wrapping_sub(e));
                }
            }
            self.expect = Some(x.wrapping_add(1));
        }
        s.rx += bytes.len() as u64;
    }
}

fn now_us() -> u64 {
    esp_hal::time::Instant::now()
        .duration_since_epoch()
        .as_micros()
}

struct Line {
    buf: [u8; 160],
    len: usize,
}

impl core::fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let n = s.len().min(self.buf.len() - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

fn say(serial: &mut impl Serial, args: core::fmt::Arguments) {
    let mut l = Line {
        buf: [0; 160],
        len: 0,
    };
    let _ = l.write_fmt(args);
    serial.write_line(LineKind::Firmware, &[&l.buf[..l.len]]);
}

fn halt(serial: &mut impl Serial) -> ! {
    wasmicon_port::idle::halt(serial)
}

fn uart1_loopback(sync: fn()) {
    UART1::regs().conf0().modify(|_, w| w.loopback().set_bit());
    sync();
}

/// Reads and clears the raw RX FIFO overflow bit.
fn take_ovf() -> bool {
    let r = UART1::regs();
    let set = r.int_raw().read().rxfifo_ovf().bit_is_set();
    if set {
        r.int_clr().write(|w| w.rxfifo_ovf().clear_bit_by_one());
    }
    set
}

/// Runs the spike forever. `mem` must be valid for the DMA (the caller
/// picks the region); `sync` latches UART configuration registers on chips
/// that need it (C5, P4).
pub fn run(
    serial: &mut impl Serial,
    uart1: UART1<'static>,
    uhci0: UHCI0<'static>,
    channel: impl UhciDmaChannel<'static>,
    mem: &'static mut core::mem::MaybeUninit<SpikeMem>,
    sync: fn(),
    writeback: fn(usize, usize),
    pin: Option<esp_hal::gpio::AnyPin<'static>>,
) -> ! {
    let mem_addr = mem.as_ptr() as usize;
    // The region may be uninitialized (dram2_uninit): write all of it.
    let mem = mem.write(SpikeMem {
        rx_desc: [DmaDescriptor::EMPTY; RX_DESCS],
        tx_desc: [DmaDescriptor::EMPTY; 16],
        rx_buf: [0; RX_LEN],
        tx_buf: [0; TX_LEN],
    });
    for (i, b) in mem.tx_buf.iter_mut().enumerate() {
        *b = i as u8;
    }
    say(
        serial,
        format_args!(
            "spike start baud={} phase_s={} mem=0x{:08x} rx={}x{} tx_loop={}",
            BAUD,
            PHASE_S,
            mem_addr,
            RX_DESCS,
            RX_LEN / RX_DESCS,
            TX_LEN
        ),
    );

    let rx_desc = DmaAlignedMut::new(&mut mem.rx_desc[..]);
    let rx_buf = DmaAlignedMut::new(&mut mem.rx_buf[..]);
    let tx_desc = DmaAlignedMut::new(&mut mem.tx_desc[..]);
    let tx_buf = DmaAlignedMut::new(&mut mem.tx_buf[..]);
    let (rx_desc, rx_buf, tx_desc, tx_buf) = match (rx_desc, rx_buf, tx_desc, tx_buf) {
        (Ok(a), Ok(b), Ok(c), Ok(d)) => (a, b, c, d),
        (a, b, c, d) => {
            say(
                serial,
                format_args!(
                    "spike dma-mem rejected: {:?} {:?} {:?} {:?}",
                    a.err(),
                    b.err(),
                    c.err(),
                    d.err()
                ),
            );
            halt(serial)
        }
    };
    let mut rx_stream = match DmaRxStreamBuf::new(rx_desc, rx_buf) {
        Ok(b) => Some(b),
        Err(e) => {
            say(serial, format_args!("spike rx stream buf: {:?}", e));
            halt(serial)
        }
    };
    let loop_buf = match DmaLoopBuf::new(tx_desc, tx_buf) {
        Ok(b) => b,
        Err(e) => {
            say(serial, format_args!("spike loop buf: {:?}", e));
            halt(serial)
        }
    };
    // `DmaLoopBuf` writes back neither its descriptor nor its data, and the
    // P4's internal RAM is cached: without this the DMA sends stale memory.
    writeback(mem_addr, core::mem::size_of::<SpikeMem>());

    let uart = match Uart::new(uart1, UartConfig::default().with_baudrate(BAUD)) {
        Ok(u) => u,
        Err(e) => {
            say(serial, format_args!("spike uart1: {:?}", e));
            halt(serial)
        }
    };
    // Loopback: through one pad (TX out, RX in on the same GPIO) where the
    // port names one, else the UART's own CONF0 loopback with no pins.
    let use_loopback_bit = pin.is_none();
    let mut uart = match pin {
        Some(pin) => {
            // SAFETY: the pin is handed over by the port and used by nothing
            // else; its two halves go to this one UART.
            let (i, o) = unsafe { pin.split() };
            uart.with_rx(i).with_tx(o)
        }
        None => uart.with_rx(esp_hal::gpio::Level::High),
    };
    if use_loopback_bit {
        uart1_loopback(sync);
    }
    say(
        serial,
        format_args!(
            "spike loopback={}",
            if use_loopback_bit { "conf0" } else { "pad" }
        ),
    );
    {
        let wrote = uart.write(&[0x11, 0x22, 0x33]).unwrap_or(0);
        let t0 = now_us();
        while now_us() - t0 < 5_000 {}
        let st = UART1::regs().status().read();
        let mut got = [0u8; 8];
        let n = uart.read_buffered(&mut got).unwrap_or(0);
        say(
            serial,
            format_args!(
                "spike plain-loopback wrote={} read={} data={:02x?} conf0=0x{:08x} status=0x{:08x} int_raw=0x{:08x}",
                wrote,
                n,
                &got[..n],
                UART1::regs().conf0().read().bits(),
                st.bits(),
                UART1::regs().int_raw().read().bits()
            ),
        );
    }
    let mut uhci = Uhci::new(uart, uhci0, channel);
    // 128-byte packets: each descriptor of 128 closes at the packet length
    // or when the line goes idle.
    let _ = uhci.apply_rx_config(&uhci::RxConfig::default().with_chunk_limit(128));
    let _ = uhci.apply_tx_config(
        &uhci::TxConfig::default()
            .with_idle_eof(true)
            .with_len_eof(true),
    );
    if use_loopback_bit {
        uart1_loopback(sync);
    }
    let (mut rx, mut tx) = uhci.split();

    // Idle EOF: a short burst on an otherwise idle line. If UHCI closes the
    // descriptor on idle, the bytes become visible; if it waits for 128
    // bytes, they stay invisible.
    {
        let buf = rx_stream.take().unwrap();
        let mut tr = match rx.read(buf) {
            Ok(t) => t,
            Err((e, _, _)) => {
                say(serial, format_args!("spike rx read (idle test): {:?}", e));
                halt(serial)
            }
        };
        let burst = [0xA0u8, 0xA1, 0xA2, 0xA3, 0xA4];
        let t0 = now_us();
        let wrote = tx.uart_tx.write(&burst).unwrap_or(0);
        let mut first_us = None;
        let mut seen = 0;
        while now_us() - t0 < 50_000 {
            seen = tr.available_bytes();
            if seen > 0 && first_us.is_none() {
                first_us = Some(now_us() - t0);
            }
        }
        let fifo_cnt = UART1::regs().status().read().rxfifo_cnt().bits();
        let (data, eof) = tr.peek_until_eof();
        let mut got = [0u8; 8];
        let n = data.len().min(8);
        got[..n].copy_from_slice(&data[..n]);
        say(
            serial,
            format_args!(
                "spike idle_eof wrote={} avail={} eof={} first_us={:?} rxfifo_cnt={} data={:02x?} conf0=0x{:08x} status=0x{:08x}",
                wrote,
                seen,
                eof as u8,
                first_us,
                fifo_cnt,
                &got[..n],
                UART1::regs().conf0().read().bits(),
                UART1::regs().status().read().bits()
            ),
        );
        let (r, b) = tr.cancel();
        rx = r;
        rx_stream = Some(b);
    }

    // The endless sender.
    let _tx_transfer = match tx.write(loop_buf) {
        Ok(t) => t,
        Err((e, _, _)) => {
            say(serial, format_args!("spike tx loop: {:?}", e));
            halt(serial)
        }
    };

    let mut mode = Mode::Fifo;
    let mut rx_opt = Some(rx);
    let mut tr_opt = None;
    let mut phase_start = now_us();
    loop {
        // Phase setup.
        let mut checker = Checker { expect: None };
        // Drop what an earlier phase left in the FIFO.
        if let Some(r) = rx_opt.as_mut() {
            let mut sink = [0u8; 128];
            while matches!(r.uart_rx.read_buffered(&mut sink), Ok(n) if n > 0) {}
            let _ = r.uart_rx.read_buffered(&mut sink);
        }
        take_ovf();
        if mode == Mode::Dma {
            let r = rx_opt.take().unwrap();
            match r.read(rx_stream.take().unwrap()) {
                Ok(t) => tr_opt = Some(t),
                Err((e, _, _)) => {
                    say(serial, format_args!("spike rx read: {:?}", e));
                    halt(serial)
                }
            }
        }
        let mut s = Stats::default();
        let mut win_start = now_us();
        let mut last = win_start;
        let mut last_byte = win_start;
        let mut after_report = false;
        let mut sec = 0u32;
        let mut fifo = [0u8; 128];
        loop {
            let now = now_us();
            let d = now - last;
            last = now;
            if d > 200 {
                s.halts += 1;
            }
            if d > s.maxgap {
                s.maxgap = d;
            }
            let gaps_before = s.gaps;
            match mode {
                Mode::Fifo => {
                    let r = rx_opt.as_mut().unwrap();
                    match r.uart_rx.read_buffered(&mut fifo) {
                        Ok(n) => checker.feed(&mut s, &fifo[..n]),
                        Err(_) => s.ovf += 1,
                    }
                }
                Mode::Dma => {
                    let tr = tr_opt.as_mut().unwrap();
                    loop {
                        let data = tr.peek();
                        let n = data.len();
                        if n == 0 {
                            break;
                        }
                        checker.feed(&mut s, data);
                        tr.consume(n);
                        last_byte = now_us();
                    }
                    if take_ovf() {
                        s.ovf += 1;
                    }
                    // A halt can fall between the drain above and this
                    // check, so look at the ring again before calling it a
                    // stall.
                    if now_us() - last_byte > 30_000
                        && tr_opt.as_mut().unwrap().available_bytes() == 0
                    {
                        s.stall += 1;
                        let (r, b) = tr_opt.take().unwrap().cancel();
                        match r.read(b) {
                            Ok(t) => tr_opt = Some(t),
                            Err((e, _, _)) => {
                                say(serial, format_args!("spike rx restart: {:?}", e));
                                halt(serial)
                            }
                        }
                        // The counter runs on: the bytes lost over the
                        // restart show as a break.
                        last_byte = now_us();
                    }
                }
            }
            if after_report && (s.gaps != gaps_before || s.rx > 0) {
                s.rg += s.gaps - gaps_before;
                after_report = false;
            }
            let now = now_us();
            if now - win_start >= 1_000_000 {
                // Short on purpose: the line's UART0 write stalls this
                // loop, and at 921600 the RX FIFO lasts as long as 128
                // bytes of it.
                let (fe, fg) = s.first.map_or((0, 0), |f| (f.0, f.1));
                say(
                    serial,
                    format_args!(
                        "spike m={} b={} t={} us={} rx={} g={} l={} o={} st={} h={} mg={} rg={} f={}>{}",
                        if mode == Mode::Fifo { "f" } else { "d" },
                        BAUD,
                        sec,
                        now - win_start,
                        s.rx,
                        s.gaps,
                        s.lostm,
                        s.ovf,
                        s.stall,
                        s.halts,
                        s.maxgap,
                        s.rg,
                        fe,
                        fg
                    ),
                );
                serial.poll();
                sec += 1;
                s = Stats::default();
                after_report = true;
                // The report's own time is not a halt.
                win_start = now_us();
                last = win_start;
                if mode == Mode::Dma {
                    last_byte = last_byte.max(win_start - 1000);
                }
                if win_start - phase_start >= u64::from(PHASE_S) * 1_000_000 {
                    break;
                }
            }
            serial.poll();
        }
        // Phase teardown.
        if let Some(t) = tr_opt.take() {
            let (r, b) = t.cancel();
            rx_opt = Some(r);
            rx_stream = Some(b);
        }
        mode = if mode == Mode::Fifo {
            Mode::Dma
        } else {
            Mode::Fifo
        };
        phase_start = now_us();
    }
}
