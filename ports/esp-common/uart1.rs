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
//!   `Ring` (`RxRing`: `RING_DESCS` descriptors of `RING_CHUNK` bytes). A
//!   descriptor closes when full or when the line has been idle for
//!   `uart_rx::rx_idle_bits`; only then are its bytes visible, which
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
//!   and `take` hands out bytes from there.
//! - The ring is this file's own `DmaRxBuffer`, not esp-hal 1.2.2's
//!   `DmaRxStreamBuf`, for two faults of that one on these chips
//!   (docs/verification-report.md §77):
//!   - Its `peek` ignores the read offset inside the ring's last descriptor.
//!   - On the P4, its `consume` invalidates the whole descriptor array, edits
//!     it and writes the whole array back. Descriptors share 64-byte cache
//!     lines, so the write-back can undo a descriptor the DMA closed in
//!     between, and the ring stalls.
//!
//!   The CPU reaches the descriptors and the data only through
//!   `Chip::UNCACHED`, never through the data cache, and writes only the
//!   words it changes. No cache line of the ring is ever dirty, so nothing
//!   the CPU writes back can overwrite what the DMA wrote
//!   (docs/verification-report.md §80).

use core::marker::PhantomData;
use core::mem::{offset_of, size_of, MaybeUninit};
use core::ops::Range;
use core::ptr;
use core::sync::atomic::{fence, Ordering};

use esp_hal::delay::Delay;
use esp_hal::dma::{
    BurstConfig, DmaDescriptor, DmaDescriptorFlags, DmaRxBuffer, Owner, Preparation,
};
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
    /// What to add to an address in internal RAM to reach it past the data
    /// cache: 0x4000_0000 on the P4 (its uncached alias), 0 on a chip whose
    /// internal RAM is not cached.
    const UNCACHED: usize;

    /// The addresses at which `UNCACHED` reaches the same memory past the
    /// cache. `Uart1::new` refuses a ring outside it.
    const UNCACHED_SPAN: Range<usize>;

    /// Whether the ring runs the stall watchdog (`StallWatch`, on the P4
    /// only).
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

/// Orders the CPU's accesses to the ring, and to the DMA's registers, before
/// and after it: none moves across. On RISC-V (C5, P4) `fence iorw, iorw`,
/// which also covers device and I/O memory, where the `fence rw, rw` of a
/// Rust fence does not; on Xtensa (S3) the Rust fence, a `memw`.
fn order() {
    fence(Ordering::SeqCst);
    #[cfg(target_arch = "riscv32")]
    // SAFETY: a fence instruction; it touches no memory and no register.
    unsafe {
        core::arch::asm!("fence iorw, iorw", options(nostack, preserves_flags));
    }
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
/// 64-byte aligned and padded to it, so that on the P4 no cache line holds
/// both this ring and anything else. That is what keeps the ring's lines
/// clean: a line shared with another static would turn dirty when the CPU
/// writes that static, and its write-back, whenever the cache evicts it,
/// would put old ring bytes over what the DMA wrote (the fault of
/// docs/verification-report.md §77). It also keeps the write-back in
/// `Uart1::new` off everything else. Keep the alignment, and keep `Ring` a
/// static of its own, not a field of another struct.
#[repr(C, align(64))]
pub struct Ring {
    buf: [u8; RING_LEN],
    desc: [DmaDescriptor; RING_DESCS],
}

type Transfer<C> = UhciDmaRxTransfer<'static, Blocking, RxRing<C>>;

/// The receive ring while no transfer holds it.
///
/// Descriptor `i` points at bytes `i * RING_CHUNK..` of the buffer. They
/// form a chain, not a circle: the last points nowhere, and each one the
/// port has read is put back at the end (`RingView::pop`). The DMA stops at
/// the end of the chain, which `take` reports as a loss. It may also stop
/// with one descriptor free, if it entered the last one before `pop` linked
/// another behind it; the ring then held `RING_DESCS - 1` closed
/// descriptors, which `uart_rx::RING_DESCS` keeps enough for what
/// wit/uart.wit promises (4096 bytes or 32 bursts, whichever fills first).
///
/// The DMA gets the addresses the CPU's data cache uses; the CPU itself
/// reads and writes the ring only at `Chip::UNCACHED` past them, with
/// volatile accesses (see the module comment).
pub struct RxRing<C: Chip> {
    ring: *mut Ring,
    chip: PhantomData<C>,
}

impl<C: Chip> RxRing<C> {
    /// The address of descriptor `i`, as the DMA uses it.
    ///
    /// Addresses are computed as integers: the CPU's addresses lie past the
    /// end of `Ring` (the P4's alias), where pointer arithmetic on a pointer
    /// into `Ring` would leave its allocation.
    fn desc_addr(&self, i: usize) -> usize {
        debug_assert!(i < RING_DESCS);
        self.ring as usize + offset_of!(Ring, desc) + i * size_of::<DmaDescriptor>()
    }

    /// Descriptor `i`, at the address the DMA uses.
    fn desc(&self, i: usize) -> *mut DmaDescriptor {
        self.desc_addr(i) as *mut DmaDescriptor
    }

    /// The bytes of descriptor `i`, at the address the DMA uses.
    fn chunk(&self, i: usize) -> *mut u8 {
        debug_assert!(i < RING_DESCS);
        (self.ring as usize + offset_of!(Ring, buf) + i * RING_CHUNK) as *mut u8
    }

    /// The field at `offset` of descriptor `i`, at the address the CPU uses:
    /// past the data cache, `Chip::UNCACHED` beyond the DMA's.
    fn field<T>(&self, i: usize, offset: usize) -> *mut T {
        (self.desc_addr(i) + C::UNCACHED + offset) as *mut T
    }

    /// The flags of descriptor `i` as the DMA last wrote them.
    fn flags(&self, i: usize) -> DmaDescriptor {
        let p = self.field::<DmaDescriptorFlags>(i, offset_of!(DmaDescriptor, flags));
        // SAFETY: `p` is the flags word of descriptor `i` (`i < RING_DESCS`,
        // inside `Ring`), reached through `Chip::UNCACHED`, which
        // `Uart1::new` checked covers the ring; the word is aligned and the
        // ring lives as long as `self`. A volatile read of it races with
        // nothing the CPU does, and the DMA writes the word whole.
        let flags = unsafe { ptr::read_volatile(p) };
        DmaDescriptor {
            flags,
            ..DmaDescriptor::EMPTY
        }
    }

    /// Hands descriptor `i` to the DMA, empty, and ends the chain at it. Its
    /// `next` is cleared first: once the previous descriptor points here,
    /// the DMA may enter it at once.
    fn give(&self, i: usize) {
        let next = self.field::<*mut DmaDescriptor>(i, offset_of!(DmaDescriptor, next));
        let flags = self.field::<DmaDescriptorFlags>(i, offset_of!(DmaDescriptor, flags));
        // SAFETY: `next` and `flags` are those words of descriptor `i`
        // (`i < RING_DESCS`, inside `Ring`), aligned, reached through
        // `Chip::UNCACHED`, which `Uart1::new` checked covers the ring. The
        // DMA does not own descriptor `i` and no descriptor points at it:
        // the CPU has just read it (`pop`, before `link` points the previous
        // one here), or the transfer has not started (`prepare`). So the DMA
        // neither reads nor writes these words now.
        unsafe {
            ptr::write_volatile(next, ptr::null_mut());
            ptr::write_volatile(flags, empty_flags());
        }
    }

    /// Points descriptor `i` at descriptor `j`.
    fn link(&self, i: usize, j: usize) {
        let next = self.field::<*mut DmaDescriptor>(i, offset_of!(DmaDescriptor, next));
        // SAFETY: `next` is that word of descriptor `i` (`i < RING_DESCS`,
        // inside `Ring`), aligned, reached through `Chip::UNCACHED`, which
        // `Uart1::new` checked covers the ring. The DMA writes only the flags
        // word of a descriptor it owns and reads `next` only to move on, so a
        // volatile write of `next` never tears what it reads.
        unsafe { ptr::write_volatile(next, self.desc(j)) };
    }
}

/// The flags of an empty descriptor owned by the DMA.
fn empty_flags() -> DmaDescriptorFlags {
    let mut d = DmaDescriptor::EMPTY;
    d.set_size(RING_CHUNK);
    d.reset_for_rx();
    d.flags
}

// SAFETY: `prepare` builds the whole chain in `Ring`, which `RxRing` alone
// reaches while it exists, and returns its first descriptor. The DMA writes
// only into the descriptors and bytes of that chain.
unsafe impl<C: Chip> DmaRxBuffer for RxRing<C> {
    type View = RingView<C>;
    type Final = RxRing<C>;

    fn prepare(&mut self) -> Preparation {
        for i in 0..RING_DESCS {
            let buffer = self.field::<*mut u8>(i, offset_of!(DmaDescriptor, buffer));
            // SAFETY: `buffer` is that word of descriptor `i`
            // (`i < RING_DESCS`, inside `Ring`), aligned, reached through
            // `Chip::UNCACHED`, which `Uart1::new` checked covers the ring.
            // No transfer holds the ring, so the DMA reads none of it.
            unsafe { ptr::write_volatile(buffer, self.chunk(i)) };
            self.give(i);
            if i > 0 {
                self.link(i - 1, i);
            }
        }
        // Every write above reaches memory before the DMA is started.
        order();
        // No PSRAM, the default burst, the owner check left to the channel.
        Preparation {
            start: self.desc(0),
            accesses_psram: false,
            burst_transfer: BurstConfig::default(),
            check_owner: None,
            auto_write_back: true,
        }
    }

    fn into_view(self) -> RingView<C> {
        RingView { ring: self, idx: 0 }
    }

    fn from_view(view: RingView<C>) -> RxRing<C> {
        view.ring
    }
}

/// The ring while a transfer holds it: `idx` is the next descriptor to read.
pub struct RingView<C: Chip> {
    ring: RxRing<C>,
    idx: usize,
}

impl<C: Chip> RingView<C> {
    /// The descriptors the DMA has closed and the port not read: (how many,
    /// the bytes in them).
    fn available(&self) -> (usize, usize) {
        let mut bytes = 0;
        for k in 0..RING_DESCS {
            let d = self.ring.flags((self.idx + k) % RING_DESCS);
            if d.owner() == Owner::Dma {
                return (k, bytes);
            }
            bytes += d.len();
        }
        (RING_DESCS, bytes)
    }

    /// Moves the next descriptor's bytes into `out` and hands the descriptor
    /// back to the DMA, at the end of the chain. Returns how many bytes it
    /// held (0 for an empty one), or `None` while the DMA still owns it.
    /// `out` must hold `RING_CHUNK` bytes.
    fn pop(&mut self, out: &mut [u8]) -> Option<usize> {
        let i = self.idx;
        let d = self.ring.flags(i);
        if d.owner() == Owner::Dma {
            return None;
        }
        // The bytes are read after the flags that say they are there.
        order();
        let n = d.len().min(RING_CHUNK);
        let src = self.ring.chunk(i) as usize + C::UNCACHED;
        // Whole words: `chunk` is `RING_CHUNK`-aligned (`Ring` is 64-byte
        // aligned and `buf` comes first), so the words stay inside it.
        for (w, dst) in out[..n].chunks_mut(4).enumerate() {
            // SAFETY: word `w` of descriptor `i`'s bytes (`w < RING_CHUNK /
            // 4`), aligned, inside `Ring`, reached through `Chip::UNCACHED`,
            // which `Uart1::new` checked covers the ring. The DMA closed the
            // descriptor (its flags say so, read before this) and writes it
            // again only after `give` below.
            let word = unsafe { ptr::read_volatile((src + 4 * w) as *const u32) };
            dst.copy_from_slice(&word.to_le_bytes()[..dst.len()]);
        }
        // The bytes are read before the DMA may write the descriptor again.
        order();
        self.ring.give(i);
        order();
        self.ring.link((i + RING_DESCS - 1) % RING_DESCS, i);
        self.idx = (i + 1) % RING_DESCS;
        Some(n)
    }
}

/// Bytes `Running::stage` holds: what is left of one descriptor after a
/// read, plus the next descriptor.
const STAGE: usize = UART_MAX_READ - 1 + RING_CHUNK;

/// A running receive ring.
struct Running<C: Chip> {
    transfer: Transfer<C>,
    /// Descriptors consumed from the ring since it started, for
    /// `StallWatch`.
    taken: u64,
    watch: StallWatch,
    /// Bytes consumed from the ring and not yet handed out: the ring is
    /// consumed whole descriptors at a time (see the module comment).
    stage: [u8; STAGE],
    /// How many bytes at the start of `stage` are valid.
    staged: usize,
}

/// The receive half of an open UART1.
enum Rx<C: Chip> {
    Running(Running<C>),
    /// Restarting the ring failed; its memory is back in `Uart1::ring` and
    /// the next `take` tries again.
    Stopped(UhciRx<'static, Blocking>),
}

/// An open UART1.
struct Open<C: Chip> {
    tx: UhciTx<'static, Blocking>,
    /// `None` only inside `restart`.
    rx: Option<Rx<C>>,
    pins: UartPins,
}

/// UART1 and its receive ring.
pub struct Uart1<C: Chip> {
    open: Option<Open<C>>,
    /// The ring while no transfer holds it. `None` while one does.
    ring: Option<RxRing<C>>,
}

impl<C: Chip> Uart1<C> {
    /// Takes the ring's memory and builds the ring.
    ///
    /// # Panics
    /// If the ring lies outside `Chip::UNCACHED_SPAN`: the CPU would then
    /// reach other memory than the DMA, or none at all.
    pub fn new(mem: &'static mut MaybeUninit<Ring>) -> Self {
        let addr = mem.as_ptr() as usize;
        assert!(
            C::UNCACHED_SPAN.start <= addr && addr + size_of::<Ring>() <= C::UNCACHED_SPAN.end,
            "uart1: ring outside the uncached alias"
        );
        // The memory may be uninitialized (`.dram2_uninit`): zero all of it,
        // in place, not through a 6.9 KiB value on the stack
        // (docs/decisions.md A-17).
        // SAFETY: `mem` is valid for writes of one `Ring`.
        unsafe { ptr::write_bytes(mem.as_mut_ptr(), 0, 1) };
        // The zeros, and whatever the startup code wrote here, may sit dirty
        // in the P4's cache; written back late they would overwrite what the
        // DMA received. After this the CPU reaches the ring only past the
        // cache (`RxRing`), so no line of it becomes dirty again.
        C::writeback(addr, size_of::<Ring>());
        Uart1 {
            open: None,
            ring: Some(RxRing {
                ring: mem.as_mut_ptr(),
                chip: PhantomData,
            }),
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
        let Uart1 { open, ring } = self;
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
        let (closed, available) = run.transfer.available();
        let (dma_stopped, dma_done) = C::dma_rx_status();
        let uart_lost = take_uart_errors();
        let stalled = C::WATCH_STALL
            && run
                .watch
                .stalled(now_us, dma_done, run.taken + closed as u64);
        if uart_lost || dma_stopped || stalled {
            restart::<C>(&mut open.rx, ring);
            return Err(ErrorCode::Io);
        }
        if run.staged + available < buf.len() {
            return Ok(UartTake::Waiting);
        }
        // Move whole descriptors into `stage` until it holds the read.
        while run.staged < buf.len() {
            // `staged < buf.len() <= UART_MAX_READ`, so at least `RING_CHUNK`
            // bytes of `stage` are free.
            let Some(k) = run.transfer.pop(&mut run.stage[run.staged..]) else {
                break;
            };
            run.staged += k;
            run.taken += 1;
        }
        if run.staged < buf.len() {
            // `available` counted bytes the ring did not hand over:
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
fn restart<C: Chip>(rx: &mut Option<Rx<C>>, ring: &mut Option<RxRing<C>>) {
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

impl<C: Chip> Running<C> {
    fn new(transfer: Transfer<C>) -> Self {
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
