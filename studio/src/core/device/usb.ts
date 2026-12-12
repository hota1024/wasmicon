// USB identities of the ESP chips' own serial port, shared by the ESP flasher and the Console.

/** Espressif's USB vendor ID (USB-Serial-JTAG and USB-OTG). */
export const ESPRESSIF_VID = 0x303a;

/**
 * The ESP chips' USB-Serial-JTAG: Espressif's fixed product ID, which the
 * firmware cannot change. Its one CDC port is the board's console on the ESP
 * ports (docs/decisions.md A-18; `USB_SERIAL_JTAG` in the CLI's monitor.rs).
 */
export const PID_USB_SERIAL_JTAG = 0x1001;
