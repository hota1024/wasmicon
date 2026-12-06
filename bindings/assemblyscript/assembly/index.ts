// Guest-side bindings of the Wasmicon HAL and device layer (AssemblyScript).
//
// generated.ts is the output of wasmicon-gen; do not edit it by hand.
// This file adds thin wrappers over the generated @external declarations.
//
// Unlike the Rust binding, AssemblyScript has no Drop (and no finalizer runs
// under --runtime stub). Release a handle by calling close() explicitly.

import {
  DisplayPixelFormat,
  ErrorCode,
  GpioLevel,
  GpioPinMode,
  I2cSpeed,
  SpiMode,
  UartParity,
  UartStopBits,
  assets_blob_drop,
  assets_blob_len,
  assets_blob_open,
  assets_blob_read,
  board_pin_by_role,
  display_screen_drop,
  display_screen_fill_rect,
  display_screen_format,
  display_screen_height,
  display_screen_open,
  display_screen_present,
  display_screen_set_palette,
  display_screen_width,
  display_screen_write_rect,
  gpio_pin_drop,
  gpio_pin_open,
  gpio_pin_read,
  gpio_pin_set_mode,
  gpio_pin_toggle,
  gpio_pin_write,
  i2c_bus_drop,
  i2c_bus_open,
  i2c_bus_read,
  i2c_bus_write,
  i2c_bus_write_read,
  console_read,
  console_write,
  spi_bus_drop,
  spi_bus_open,
  spi_bus_transfer,
  spi_bus_write,
  time_now_us,
  time_sleep_ms,
  time_sleep_us,
  touch_panel_drop,
  touch_panel_open,
  touch_panel_read,
  uart_port_drop,
  uart_port_flush,
  uart_port_open,
  uart_port_read,
  uart_port_write,
} from "./generated";

export {
  DisplayPixelFormat as PixelFormat,
  ErrorCode,
  GpioLevel as Level,
  GpioPinMode as PinMode,
  I2cSpeed as Speed,
  SpiMode,
  UartParity as Parity,
  UartStopBits as StopBits,
};

/// Scratch space for out-pointers. The guest is single-threaded, so it can be reused.
const out32 = new Uint32Array(1);

/// An open GPIO pin.
export class Pin {
  constructor(public handle: u32) {}

  /// Opens the pin in the given mode. Returns null on failure.
  static open(index: u32, mode: GpioPinMode): Pin | null {
    const status = gpio_pin_open(index, mode as u32, out32.dataStart);
    if (status != 0) return null;
    return new Pin(out32[0]);
  }

  /// Changes the pin mode. Returns 0 on success.
  setMode(mode: GpioPinMode): u32 {
    return gpio_pin_set_mode(this.handle, mode as u32);
  }

  /// Reads the current input level. Returns -1 on failure.
  read(): i32 {
    const status = gpio_pin_read(this.handle, out32.dataStart);
    if (status != 0) return -1;
    return out32[0] as i32;
  }

  /// Sets the output level. Returns 0 on success.
  write(level: GpioLevel): u32 {
    return gpio_pin_write(this.handle, level as u32);
  }

  /// Inverts the output level. Returns 0 on success.
  toggle(): u32 {
    return gpio_pin_toggle(this.handle);
  }

  /// Releases the pin. Call it explicitly; AssemblyScript has no Drop.
  close(): void {
    gpio_pin_drop(this.handle);
  }
}

/// An open I2C bus.
export class I2cBus {
  constructor(public handle: u32) {}

  static open(index: u32, speed: I2cSpeed): I2cBus | null {
    const status = i2c_bus_open(index, speed as u32, out32.dataStart);
    if (status != 0) return null;
    return new I2cBus(out32[0]);
  }

  write(address: u16, data: Uint8Array): u32 {
    return i2c_bus_write(this.handle, address as u32, data.dataStart, data.length);
  }

  /// Reads buf.length bytes. Returns the number of bytes read, or -1 on failure.
  read(address: u16, buf: Uint8Array): i32 {
    const cap = buf.length as u32;
    const status = i2c_bus_read(
      this.handle,
      address as u32,
      cap,
      buf.dataStart,
      cap,
      out32.dataStart
    );
    if (status != 0) return -1;
    return out32[0] as i32;
  }

  writeRead(address: u16, data: Uint8Array, buf: Uint8Array): i32 {
    const cap = buf.length as u32;
    const status = i2c_bus_write_read(
      this.handle,
      address as u32,
      data.dataStart,
      data.length,
      cap,
      buf.dataStart,
      cap,
      out32.dataStart
    );
    if (status != 0) return -1;
    return out32[0] as i32;
  }

  close(): void {
    i2c_bus_drop(this.handle);
  }
}

/// An open SPI bus. The guest drives CS and DC through gpio.
export class SpiBus {
  constructor(public handle: u32) {}

  static open(index: u32, frequencyHz: u32, mode: SpiMode): SpiBus | null {
    const status = spi_bus_open(index, frequencyHz, mode as u32, out32.dataStart);
    if (status != 0) return null;
    return new SpiBus(out32[0]);
  }

  write(data: Uint8Array): u32 {
    return spi_bus_write(this.handle, data.dataStart, data.length);
  }

  transfer(data: Uint8Array, buf: Uint8Array): i32 {
    const status = spi_bus_transfer(
      this.handle,
      data.dataStart,
      data.length,
      buf.dataStart,
      buf.length,
      out32.dataStart
    );
    if (status != 0) return -1;
    return out32[0] as i32;
  }

  close(): void {
    spi_bus_drop(this.handle);
  }
}

/// An open UART. Index 1 is the guest's on every board (docs/abi-spec.md §7).
export class UartPort {
  constructor(public handle: u32) {}

  /// Opens the UART at `baud` (1200 to 1000000). Returns null on failure.
  static open(index: u32, baud: u32, parity: UartParity, stopBits: UartStopBits): UartPort | null {
    const status = uart_port_open(index, baud, parity as u32, stopBits as u32, out32.dataStart);
    if (status != 0) return null;
    return new UartPort(out32[0]);
  }

  /// Sends data. Returns 0 on success.
  write(data: Uint8Array): u32 {
    return uart_port_write(this.handle, data.dataStart, data.length);
  }

  /// Waits until every byte written so far has left the TX pin. Returns 0 on success.
  flush(): u32 {
    return uart_port_flush(this.handle);
  }

  /// Reads exactly buf.length bytes (1 to 32), waiting at most timeoutMs milliseconds.
  /// Returns the status: 0 on success, the `timeout` status when fewer bytes arrived
  /// (none are consumed), the `io` status when received bytes were lost.
  read(buf: Uint8Array, timeoutMs: u32): u32 {
    const cap = buf.length as u32;
    return uart_port_read(this.handle, cap, timeoutMs, buf.dataStart, cap, out32.dataStart);
  }

  /// Waits for pending TX bytes and releases the UART. Call it explicitly; AssemblyScript has no Drop.
  close(): void {
    uart_port_drop(this.handle);
  }
}

/// Monotonic time and blocking delays.
export namespace time {
  export function nowUs(): u64 {
    return time_now_us();
  }
  export function sleepMs(ms: u32): void {
    time_sleep_ms(ms);
  }
  export function sleepUs(us: u32): void {
    time_sleep_us(us);
  }
}

/// The board's console: bytes to and from the developer's PC (wit/console.wit).
export namespace console {
  /// The most bytes one read takes.
  export const MAX_READ: u32 = 32;

  /// Sends `data` to the PC as it is. Never waits, and never fails.
  export function write(data: Uint8Array): void {
    console_write(data.dataStart, data.length as u32);
  }

  /// Sends a string, encoded as UTF-8.
  export function writeString(text: string): void {
    const bytes = String.UTF8.encode(text);
    console_write(changetype<usize>(bytes), bytes.byteLength);
  }

  /// Reads exactly `buf.length` bytes (1 to MAX_READ), waiting at most `timeoutMs`.
  /// Returns the status (0 = success, ErrorCode.Timeout + 1 when too few arrived).
  export function read(buf: Uint8Array, timeoutMs: u32): u32 {
    const cap = buf.length as u32;
    return console_read(cap, timeoutMs, buf.dataStart, cap, out32.dataStart);
  }
}

/// How important a log message is.
export enum LogLevel {
  Error,
  Warn,
  Info,
  Debug,
}

/// Log lines on the console: `[<level>] <message>` and a line end
/// (docs/console-proposal.md §6). As in the Rust binding, a line of up to LINE_MAX bytes
/// goes out in one write and a longer one in three, so an app traces the same in every
/// language.
export namespace log {
  /// The longest line written in one piece, line end included.
  export const LINE_MAX: i32 = 256;

  function prefix(level: LogLevel): string {
    switch (level) {
      case LogLevel.Error:
        return "[error] ";
      case LogLevel.Warn:
        return "[warn] ";
      case LogLevel.Info:
        return "[info] ";
      default:
        return "[debug] ";
    }
  }

  export function write(level: LogLevel, message: string): void {
    const head = prefix(level);
    const body = String.UTF8.encode(message);
    if (head.length + body.byteLength + 2 > LINE_MAX) {
      console.writeString(head);
      console_write(changetype<usize>(body), body.byteLength);
      console.writeString("\r\n");
      return;
    }
    console.writeString(head + message + "\r\n");
  }
  export function error(message: string): void {
    write(LogLevel.Error, message);
  }
  export function warn(message: string): void {
    write(LogLevel.Warn, message);
  }
  export function info(message: string): void {
    write(LogLevel.Info, message);
  }
  export function debug(message: string): void {
    write(LogLevel.Debug, message);
  }
}

/// Board-specific pin assignment.
export namespace board {
  /// Looks up the GPIO number of a role name. Returns -1 if there is no assignment.
  export function pinByRole(role: string): i32 {
    const bytes = String.UTF8.encode(role);
    const status = board_pin_by_role(
      changetype<usize>(bytes),
      bytes.byteLength,
      out32.dataStart
    );
    if (status != 0) return -1;
    return out32[0] as i32;
  }
}

/// An open asset: read-only data shipped next to the app (docs/app-workflow.md §3.10).
export class Blob {
  constructor(public handle: u32) {}

  /// Opens the asset called name. Returns null on failure (not found, bad name,
  /// corrupt body, or four blobs already open).
  static open(name: string): Blob | null {
    const bytes = String.UTF8.encode(name);
    const status = assets_blob_open(
      changetype<usize>(bytes),
      bytes.byteLength,
      out32.dataStart
    );
    if (status != 0) return null;
    return new Blob(out32[0]);
  }

  /// Length of the asset in bytes. Returns -1 on failure.
  len(): i64 {
    const status = assets_blob_len(this.handle, out32.dataStart);
    if (status != 0) return -1;
    return out32[0] as i64;
  }

  /// Reads buf.length bytes starting offset bytes into the asset. Returns the
  /// number of bytes read (always buf.length: the host never reads short), or -1
  /// on failure.
  read(offset: u32, buf: Uint8Array): i32 {
    const cap = buf.length as u32;
    const status = assets_blob_read(
      this.handle,
      offset,
      cap,
      buf.dataStart,
      cap,
      out32.dataStart
    );
    if (status != 0) return -1;
    return out32[0] as i32;
  }

  /// Releases the handle. Call it explicitly; AssemblyScript has no Drop.
  close(): void {
    assets_blob_drop(this.handle);
  }
}

/// An open display that the host drives (device layer, docs/device-layer.md §4).
export class Screen {
  constructor(public handle: u32) {}

  /// Opens display index. Returns null on failure (no display at index, or
  /// already open).
  static open(index: u32): Screen | null {
    const status = display_screen_open(index, out32.dataStart);
    if (status != 0) return null;
    return new Screen(out32[0]);
  }

  /// Width in pixels, after the configured orientation and scale.
  width(): u32 {
    return display_screen_width(this.handle);
  }

  /// Height in pixels, after the configured orientation and scale.
  height(): u32 {
    return display_screen_height(this.handle);
  }

  /// The pixel format that writeRect and fillRect take, as a raw discriminant.
  format(): u32 {
    return display_screen_format(this.handle);
  }

  /// Fills a rectangle with one color in the screen's pixel format. Returns the status.
  fillRect(x: u32, y: u32, w: u32, h: u32, color: u32): u32 {
    return display_screen_fill_rect(this.handle, x, y, w, h, color);
  }

  /// Writes w * h pixels, row by row (RGB565: two bytes each, high byte first;
  /// indexed8: one palette index each). Returns the status.
  writeRect(x: u32, y: u32, w: u32, h: u32, pixels: Uint8Array): u32 {
    return display_screen_write_rect(this.handle, x, y, w, h, pixels.dataStart, pixels.length);
  }

  /// Sets a 256-entry palette (512 bytes, RGB565 high byte first) and switches the
  /// screen to indexed8. The palette applies to later writes. Returns the status.
  setPalette(colors: Uint8Array): u32 {
    return display_screen_set_palette(this.handle, colors.dataStart, colors.length);
  }

  /// Makes everything drawn so far visible. Call it after drawing. Returns the status.
  present(): u32 {
    return display_screen_present(this.handle);
  }

  /// Releases the handle; the picture stays. Call it explicitly; AssemblyScript has no Drop.
  close(): void {
    display_screen_drop(this.handle);
  }
}

/// An open touch panel over a display that the host drives (device layer,
/// docs/device-layer.md §11).
export class Panel {
  constructor(public handle: u32) {}

  /// Opens the touch panel over display index. Returns null on failure (no
  /// touch panel at index, or already open).
  static open(index: u32): Panel | null {
    const status = touch_panel_open(index, out32.dataStart);
    if (status != 0) return null;
    return new Panel(out32[0]);
  }

  /// Reads the points touched now into buf, at most buf.length / 4 of them.
  /// Each point is 4 bytes: x, then y, each a u16 high byte first, in display
  /// pixels. Returns the number of points (0 means no touch), or -1 on failure.
  read(buf: Uint8Array): i32 {
    const cap = buf.length as u32;
    const status = touch_panel_read(this.handle, cap / 4, buf.dataStart, cap, out32.dataStart);
    if (status != 0) return -1;
    return (out32[0] / 4) as i32;
  }

  /// Releases the handle. Call it explicitly; AssemblyScript has no Drop.
  close(): void {
    touch_panel_drop(this.handle);
  }
}
