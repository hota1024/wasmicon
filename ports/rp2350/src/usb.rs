//! The USB console (docs/decisions.md A-11, docs/TODO.md §5-11).
//!
//! USB is a composite device with three interfaces: a CDC ACM console that
//! carries plain lines, a CDC ACM control interface for the channel of
//! docs/app-workflow.md §3.6 (it answers nothing yet, but is there so the
//! descriptors do not change when the channel lands), and the picotool reset
//! interface, so `picotool reboot -f -u` and `picotool load -f` reach BOOTSEL
//! without the button.
//!
//! The console carries the guest's `console.write` bytes and the firmware's
//! own lines; the trace stays on UART0. Lines go into a queue that is sent while a host has the
//! port open (DTR up), so the boot lines wait for the host instead of being
//! sent into nothing. The firmware never waits for the host: a line that does
//! not fit is dropped whole and counted, and the count goes out as a line of
//! its own once there is room. The end of the queue is kept for the
//! firmware's lines, so a trap reason still fits after a guest has filled the
//! queue with `log`. UART0 still has every line.
//!
//! The queue is the only buffer: packets go from it straight to the endpoint,
//! and a line leaves it only once the host has taken all of it. A bus reset,
//! or a port closed between two packets, sends the line again from its start
//! in the next session, so a session never opens in the middle of a line. One
//! case is left: a port closed while a packet sits on the endpoint gets that
//! packet and the rest of its line when it opens again, because the endpoint
//! cannot take a packet back.
//!
//! USB is serviced from `USBCTRL_IRQ`, not from host calls: a guest can run a
//! long time without one, and the host must still see enumeration.
//!
//! Input (docs/console-proposal.md §5): for an app that does not import
//! `console.read`, what the host sends is read and dropped in the interrupt,
//! so a terminal that types never stalls. Once an app imports it (`keep_input`)
//! the bytes go into a `ConsoleIn` buffer while it has room for a packet, and
//! a packet that does not fit stays on the endpoint, which then refuses the
//! next one, so the host waits instead of losing bytes. An OUT packet left
//! unread keeps its buffer-status bit set, and with it `USBCTRL_IRQ` pending
//! for ever; so `keep_input` turns that endpoint's per-buffer interrupt off
//! (again after every bus reset, which turns it back on) and the console reads
//! the endpoint by polling: in the interrupt, after every line and on every
//! `take_input`.

use core::cell::RefCell;
use core::sync::atomic::{AtomicBool, Ordering};

use critical_section::Mutex;
use rp235x_hal as hal;
use usb_device::LangID;
use usb_device::class_prelude::{
    ControlIn, ControlOut, EndpointAddress, InterfaceNumber, StringIndex, UsbBus, UsbBusAllocator,
    UsbClass,
};
use usb_device::control::{Recipient, RequestType};
use usb_device::descriptor::DescriptorWriter;
use usb_device::device::{StringDescriptors, UsbDevice, UsbDeviceBuilder, UsbVidPid};
use usbd_serial::{CdcAcmClass, SerialPort};
use wasmicon_port::console_in::ConsoleIn;
use wasmicon_port::line_queue::{self, LineQueue};
use wasmicon_port::serial::LineKind;

use hal::pac::interrupt;
use hal::usb::UsbBus as Bus;

/// Raspberry Pi's VID and the PID of pico-sdk's stdio USB on the RP2350.
/// A temporary pair (docs/TODO.md §5-11): picotool finds the reset interface
/// without `--vid` / `--pid` only under this VID and a PID it knows.
const VID_PID: UsbVidPid = UsbVidPid(0x2E8A, 0x0009);

/// The console's packet size, the most a full-speed bulk endpoint takes.
const PACKET: usize = 64;

/// Set by the first `init`.
static INIT: AtomicBool = AtomicBool::new(false);

/// The allocator outlives every class built on it, so it is a static.
static mut BUS: Option<UsbBusAllocator<Bus>> = None;

/// The serial number string: the chip's id in hex, built once by `init`.
static mut SERIAL: [u8; 16] = [b'0'; 16];

/// Lines waiting for the host. Apart from `STATE` so it is built at compile
/// time: it sits in .bss instead of passing through the stack in `init`.
static QUEUE: Mutex<RefCell<LineQueue>> = Mutex::new(RefCell::new(LineQueue::new()));

/// Shared by `main` (which queues lines) and `USBCTRL_IRQ` (which drains them).
static STATE: Mutex<RefCell<Slot>> = Mutex::new(RefCell::new(Slot::Empty));

/// `Option<State>` whose empty state is all zero bytes, so `STATE` lies in
/// `.bss`. `Option` would mark `None` with a nonzero value in a niche inside
/// `State`, which puts all of `STATE` in `.data` and its initial bytes in
/// flash. Boxing `State` is no option (no allocator); one static holds the
/// only value, so the empty variant wastes nothing an `Option` would not.
#[allow(clippy::large_enum_variant)]
#[repr(u8)]
enum Slot {
    Empty = 0,
    Full(State),
}

impl Slot {
    fn as_mut(&mut self) -> Option<&mut State> {
        match self {
            Slot::Empty => None,
            Slot::Full(s) => Some(s),
        }
    }
}

struct State {
    device: UsbDevice<'static, Bus>,
    console: Console,
    control: SerialPort<'static, Bus>,
    reset: PicotoolReset,
}

/// Brings USB up and starts servicing it from `USBCTRL_IRQ`. Call once; a
/// second call panics.
pub fn init(
    usb: hal::pac::USB,
    dpram: hal::pac::USB_DPRAM,
    clock: hal::clocks::UsbClock,
    resets: &mut hal::pac::RESETS,
) {
    // A second call would replace BUS under the classes that borrow it.
    assert!(
        !INIT.swap(true, Ordering::Relaxed),
        "usb::init called twice"
    );
    // The Pico 2 W routes VBUS through the CYW43439, so the controller
    // cannot sense it: force the detect bit.
    let bus = UsbBusAllocator::new(Bus::new(usb, dpram, clock, true, resets));
    // SAFETY: INIT lets this run once, from `main`, before the interrupt is
    // unmasked, so nothing else holds a reference to BUS. It is never written
    // again, so the shared reference handed to the classes stays valid for
    // 'static.
    let bus: &'static UsbBusAllocator<Bus> = unsafe { (*core::ptr::addr_of_mut!(BUS)).insert(bus) };

    let console = Console::new(bus);
    let control = SerialPort::new_with_interface_names(bus, Some("control"), Some("control"));
    let reset = PicotoolReset::new(bus);
    let device = UsbDeviceBuilder::new(bus, VID_PID)
        .strings(&[StringDescriptors::new(LangID::EN_US)
            .manufacturer("wasmicon")
            .product("wasmicon rp2350")
            .serial_number(serial_number())])
        .ok()
        .unwrap()
        .composite_with_iads()
        .build();

    critical_section::with(|cs| {
        *STATE.borrow_ref_mut(cs) = Slot::Full(State {
            device,
            console,
            control,
            reset,
        });
    });
    // SAFETY: STATE is set above, so the handler finds it. The handler only
    // touches STATE inside a critical section, as `write_line` does.
    unsafe { cortex_m::peripheral::NVIC::unmask(hal::pac::Interrupt::USBCTRL_IRQ) };
}

/// The chip's id as the boot ROM reports it in BOOTSEL. picotool, after it
/// reboots a running firmware through the reset interface, looks for the
/// BOOTSEL device by the serial number it saw, so the two must be equal.
fn serial_number() -> &'static str {
    let (high, low) = match hal::rom_data::sys_info_api::chip_info() {
        Ok(Some(info)) => (info.wafer_id, info.device_id),
        _ => (0, 0),
    };
    // SAFETY: called once, from `init` (which INIT keeps to one call), before
    // the interrupt is unmasked, so nothing else reads SERIAL; it is never
    // written again.
    let serial = unsafe { &mut *core::ptr::addr_of_mut!(SERIAL) };
    for (i, digit) in serial.iter_mut().enumerate() {
        let word = if i < 8 { high } else { low };
        let nibble = (word >> (28 - 4 * (i % 8))) & 0xF;
        *digit = b"0123456789ABCDEF"[nibble as usize];
    }
    // Only ASCII hex digits were written.
    core::str::from_utf8(serial).unwrap_or("0")
}

/// Queues one line for the console and starts sending it. Never waits: a line
/// that does not fit is dropped whole and counted. The trace is not queued;
/// it stays on UART0 (docs/TODO.md §5-11).
pub fn write_line(kind: LineKind, parts: &[&[u8]]) {
    let Some(reserve) = line_queue::reserve(kind) else {
        return;
    };
    critical_section::with(|cs| {
        let mut queue = QUEUE.borrow_ref_mut(cs);
        queue.push(parts, reserve);
        if let Some(s) = STATE.borrow_ref_mut(cs).as_mut() {
            // Arm the IN endpoint now: if it is idle, no interrupt would
            // come to drain the queue until some unrelated bus event.
            s.console.drain(&mut queue);
        }
    });
}

/// Queues one guest `console.write` and starts sending it. Never waits.
pub fn write_console(data: &[u8]) {
    critical_section::with(|cs| {
        let mut queue = QUEUE.borrow_ref_mut(cs);
        queue.push_guest(data);
        if let Some(s) = STATE.borrow_ref_mut(cs).as_mut() {
            s.console.drain(&mut queue);
        }
    });
}

/// Keeps what the host sends from now on, for an app that imports
/// `console.read`, after dropping what the endpoint still holds from before.
pub fn keep_input() {
    critical_section::with(|cs| {
        if let Some(s) = STATE.borrow_ref_mut(cs).as_mut() {
            s.console.input.release();
            s.console.pull_input();
            s.console.input.keep();
            s.console.hold_out_interrupt();
        }
    });
}

/// Drops input again once the app is over: the endpoint interrupts per
/// buffer again, and what it holds is read and dropped.
pub fn release_input() {
    critical_section::with(|cs| {
        if let Some(s) = STATE.borrow_ref_mut(cs).as_mut() {
            s.console.input.release();
            s.console.set_out_interrupt(true);
            s.console.pull_input();
        }
    });
}

/// Takes exactly `out.len()` bytes the host sent, if that many are buffered.
pub fn take_input(out: &mut [u8]) -> bool {
    critical_section::with(|cs| {
        let mut state = STATE.borrow_ref_mut(cs);
        let Some(s) = state.as_mut() else {
            return false;
        };
        s.console.pull_input();
        let taken = s.console.input.take(out);
        // Taking made room: a packet held on the endpoint may come in now.
        s.console.pull_input();
        taken
    })
}

#[interrupt]
fn USBCTRL_IRQ() {
    critical_section::with(|cs| {
        let mut state = STATE.borrow_ref_mut(cs);
        let Some(s) = state.as_mut() else { return };
        if s.device
            .poll(&mut [&mut s.console, &mut s.control, &mut s.reset])
        {
            // The control port carries nothing in yet: drop what the host
            // sends, so a terminal that writes never stalls.
            let mut sink = [0u8; 64];
            while matches!(s.control.read(&mut sink), Ok(n) if n > 0) {}
        }
        s.console.drain(&mut QUEUE.borrow_ref_mut(cs));
    });
}

/// The console: a CDC ACM class that sends packets straight from the queue.
/// `UsbDevice::poll` reports to it through `UsbClass`; `drain` applies what
/// it saw to the queue, which lives behind its own lock.
struct Console {
    cdc: CdcAcmClass<'static, Bus>,
    /// Bytes of the packet on the endpoint, until the host takes it.
    /// `Some(0)` is a zero-length packet.
    in_flight: Option<usize>,
    /// Bytes the host took since the last `drain`.
    taken: Option<usize>,
    /// The last packet was full, so a short one (empty if nothing is left)
    /// must follow to end the transfer, or the host holds the bytes back.
    full: bool,
    /// DTR as `drain` last saw it.
    open: bool,
    /// A bus reset cleared the endpoint: the line in progress starts over.
    lost: bool,
    /// What the host sent, for `console.read`.
    input: ConsoleIn,
}

impl Console {
    fn new(bus: &'static UsbBusAllocator<Bus>) -> Self {
        Console {
            cdc: CdcAcmClass::new_with_interface_names(
                bus,
                PACKET as u16,
                Some("console"),
                Some("console"),
            ),
            in_flight: None,
            taken: None,
            full: false,
            open: false,
            lost: false,
            input: ConsoleIn::new(),
        }
    }

    /// Reads what the host sent: dropped when the app does not read the
    /// console, into `input` while it has room for a whole packet, and left
    /// on the endpoint otherwise.
    fn pull_input(&mut self) {
        let mut packet = [0u8; PACKET];
        loop {
            if self.input.keeping() && self.input.room() < PACKET {
                return;
            }
            match self.cdc.read_packet(&mut packet) {
                Ok(n) => self.input.push(&packet[..n]),
                Err(_) => return,
            }
        }
    }

    /// Stops the console's OUT endpoint from raising its buffer status, so a
    /// packet left unread does not keep `USBCTRL_IRQ` pending.
    fn hold_out_interrupt(&mut self) {
        if self.input.keeping() {
            self.set_out_interrupt(false);
        }
    }

    /// Turns the per-buffer interrupt of the console's OUT endpoint on or
    /// off. Off, it also clears the endpoint's pending buffer status.
    fn set_out_interrupt(&mut self, on: bool) {
        let ep = self.cdc.read_ep().address().index();
        // rp235x-hal numbers the endpoint control registers from EP1 IN,
        // interleaving IN and OUT, so EPn OUT is 2n - 1 (`ep_reset_all`).
        let control = 2 * ep - 1;
        // SAFETY: called inside a critical section (`keep_input`,
        // `release_input`, or `reset` from `USBCTRL_IRQ`), the only places
        // that touch USB, so nothing else accesses the registers meanwhile.
        // It sets one bit of the control register of an endpoint this class
        // owns, and clears that endpoint's buffer-status bit (write 1 to
        // clear); `ep` is 1 to 15, so `control` is within the 30 control
        // registers and the shift within 32 bits.
        unsafe {
            let dpram = &*hal::pac::USB_DPRAM::ptr();
            dpram
                .ep_control(control)
                .modify(|_, w| w.interrupt_per_buff().bit(on));
            if !on {
                let regs = &*hal::pac::USB::ptr();
                regs.buff_status().write(|w| w.bits(1 << (2 * ep + 1)));
            }
        }
    }

    /// Hands the next packet of the queue to the endpoint, if it is free and
    /// a host has the port open. Only while DTR is up: a packet sent before
    /// that goes out to nobody.
    fn drain(&mut self, queue: &mut LineQueue) {
        self.pull_input();
        if let Some(n) = self.taken.take() {
            queue.advance(n);
        }
        if core::mem::take(&mut self.lost) {
            queue.restart();
        }
        // Sending made room: the dropped count need not wait for a new line.
        queue.note_dropped(line_queue::FIRMWARE_RESERVE);
        if !self.cdc.dtr() {
            if self.open && self.in_flight.is_none() {
                // Closed between two packets: the next session gets the
                // whole line.
                queue.restart();
            }
            self.open = false;
            return;
        }
        self.open = true;
        if self.in_flight.is_some() {
            return;
        }
        let mut packet = [0u8; PACKET];
        let n = queue.peek(&mut packet);
        if n == 0 && !self.full {
            return;
        }
        // WouldBlock cannot come with nothing in flight; any other error has
        // nowhere to go. Either way the bytes stay queued for the next try.
        if self.cdc.write_packet(&packet[..n]).is_ok() {
            self.in_flight = Some(n);
            self.full = n == PACKET;
        }
    }
}

impl UsbClass<Bus> for Console {
    fn get_configuration_descriptors(
        &self,
        writer: &mut DescriptorWriter,
    ) -> usb_device::Result<()> {
        self.cdc.get_configuration_descriptors(writer)
    }

    fn get_string(&self, index: StringIndex, lang_id: LangID) -> Option<&str> {
        self.cdc.get_string(index, lang_id)
    }

    fn reset(&mut self) {
        UsbClass::<Bus>::reset(&mut self.cdc);
        self.in_flight = None;
        self.taken = None;
        self.full = false;
        self.open = false;
        self.lost = true;
        // The bus reset turned the per-buffer interrupt back on.
        self.hold_out_interrupt();
    }

    fn control_in(&mut self, xfer: ControlIn<Bus>) {
        self.cdc.control_in(xfer);
    }

    fn control_out(&mut self, xfer: ControlOut<Bus>) {
        self.cdc.control_out(xfer);
    }

    fn endpoint_out(&mut self, addr: EndpointAddress) {
        if addr == self.cdc.read_ep().address() {
            self.pull_input();
        }
    }

    fn endpoint_in_complete(&mut self, addr: EndpointAddress) {
        if addr == self.cdc.write_ep().address() {
            let n = self.in_flight.take().unwrap_or(0);
            self.taken = Some(self.taken.unwrap_or(0) + n);
        }
    }
}

// The picotool reset interface. The values are pico-sdk's
// (src/common/pico_usb_reset_interface/include/pico/usb_reset_interface.h).
// `usbd-picotool-reset` has the same class but calls the RP2040 ROM, so the
// port has its own (docs/TODO.md §5-11).
const CLASS_VENDOR_SPECIFIC: u8 = 0xFF;
const RESET_INTERFACE_SUBCLASS: u8 = 0x00;
const RESET_INTERFACE_PROTOCOL: u8 = 0x01;
const RESET_REQUEST_BOOTSEL: u8 = 0x01;
const RESET_REQUEST_FLASH: u8 = 0x02;

/// Reboots into BOOTSEL (`picotool reboot -f -u`, `load -f`) or into the
/// firmware (`picotool reboot -f`) when picotool asks.
struct PicotoolReset {
    interface: InterfaceNumber,
    name: StringIndex,
}

impl PicotoolReset {
    fn new<B: UsbBus>(alloc: &UsbBusAllocator<B>) -> Self {
        PicotoolReset {
            interface: alloc.interface(),
            name: alloc.string(),
        }
    }

    /// Whether a class request is addressed to this interface.
    fn is_mine(&self, request_type: RequestType, recipient: Recipient, index: u16) -> bool {
        request_type == RequestType::Class
            && recipient == Recipient::Interface
            && index == u16::from(u8::from(self.interface))
    }
}

impl<B: UsbBus> UsbClass<B> for PicotoolReset {
    fn get_configuration_descriptors(
        &self,
        writer: &mut DescriptorWriter,
    ) -> usb_device::Result<()> {
        writer.interface_alt(
            self.interface,
            0,
            CLASS_VENDOR_SPECIFIC,
            RESET_INTERFACE_SUBCLASS,
            RESET_INTERFACE_PROTOCOL,
            Some(self.name),
        )
    }

    fn get_string(&self, index: StringIndex, _lang_id: LangID) -> Option<&str> {
        (index == self.name).then_some("reset")
    }

    fn control_out(&mut self, xfer: ControlOut<B>) {
        let req = xfer.request();
        if !self.is_mine(req.request_type, req.recipient, req.index) {
            return;
        }
        let kind = match req.request {
            // Bits 0..=6 of wValue disable the boot ROM's interfaces as in
            // pico-sdk (bit 0: mass storage, bit 1: PICOBOOT). The activity
            // LED of bits 8.. has no pin to drive here and is ignored.
            RESET_REQUEST_BOOTSEL => hal::reboot::RebootKind::BootSel {
                msd_disabled: req.value & 0x01 != 0,
                picoboot_disabled: req.value & 0x02 != 0,
            },
            RESET_REQUEST_FLASH => hal::reboot::RebootKind::Normal,
            _ => {
                let _ = xfer.reject();
                return;
            }
        };
        // Answer first: picotool waits for the reply to the FLASH request
        // and never returns if the device resets under it. The reply is
        // armed on the endpoint and goes out on the host's next IN token
        // without the CPU, inside the 500 ms that `reboot` hands the ROM
        // before it resets.
        let _ = xfer.accept();
        hal::reboot::reboot(kind, hal::reboot::RebootArch::Normal);
    }

    fn control_in(&mut self, xfer: ControlIn<B>) {
        let req = xfer.request();
        if self.is_mine(req.request_type, req.recipient, req.index) {
            let _ = xfer.reject();
        }
    }
}
