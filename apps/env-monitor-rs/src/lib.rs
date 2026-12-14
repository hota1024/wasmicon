//! Environment monitor: an SHT40 (temperature, humidity) and a VEML7700
//! (ambient light) on one I2C bus, shown through `wasmicon:device/display`.
//!
//! Both sensors hang on `i2c.bus` 0 and are told apart by address (SHT40
//! 0x44, VEML7700 0x10). The bus is opened once and lent to both drivers,
//! since a second `open` of the same bus is `busy`. The host owns the panel,
//! so the layout comes from `width` / `height`: the same `.wasm` draws on the
//! M5Stack Tab5's 720x1280 panel and on a 320x240 ILI9341.
//!
//! - Every `PERIOD_MS` both sensors are read, the values are logged, the
//!   value areas are redrawn, then `present`.
//! - A sensor that fails shows `--` and is tried again the next round, so
//!   one sensor keeps working while the other is missing, and a sensor
//!   plugged in later appears. The VEML7700 is configured again after a
//!   failure, since a replugged module has lost its configuration.
//! - After `LOST_ROUNDS` rounds in a row in which neither sensor answered,
//!   `run` returns. On the host this is how a run ends: the I2C replay runs
//!   out and every read is `nack`.
//!
//! Reads per round, in this order (the host's I2C replay depends on it):
//! one SHT40 read of 6 bytes, then one VEML7700 `write-read` of 2 bytes.

#![no_std]

mod font;
mod sht4x;
mod veml7700;

use wasmicon_hal::display::{PixelFormat, Screen};
use wasmicon_hal::i2c::{Bus, Speed};
use wasmicon_hal::{ErrorCode, log, time};

type Result<T> = core::result::Result<T, ErrorCode>;

/// Time between rounds.
const PERIOD_MS: u32 = 1000;
/// Rounds in a row with no sensor answering before `run` returns.
const LOST_ROUNDS: u32 = 3;

const BG: u16 = 0x0841;
const HEADER: u16 = 0x1A3F;
const CARD: u16 = 0x2104;
const FG: u16 = 0xFFFF;
const MUTED: u16 = 0xA514;
const TRACK: u16 = 0x4208;
const OK: u16 = 0x07E0;
const ERR: u16 = 0xF800;

/// Largest scale of the label, header and unit text.
const MAX_SCALE: u32 = 4;
/// Largest scale of the value text.
const MAX_VALUE_SCALE: u32 = 12;
/// Largest `write_rect` in bytes: one glyph at scale 4, the size
/// display-demo-rs draws on every board. Bigger glyphs go in bands of rows.
const CHUNK: usize = 32 * 32 * 2;

/// Longest value text: `-45.0`, `100.0`, `999.9`, `4404`.
const VALUE_CHARS: u32 = 5;
/// Longest label (`LIGHT`) and unit (`LX`).
const LABEL_CHARS: u32 = 5;
const UNIT_CHARS: u32 = 2;

/// One card: a quantity, its unit and its bar.
struct Card {
    label: &'static [u8],
    unit: &'static [u8],
    accent: u16,
    /// The value, in hundredths of the unit, that fills the bar.
    full: i32,
}

/// Temperature (bar 0..50 C), humidity (0..100 %), light (0..2000 lx).
const CARDS: [Card; 3] = [
    Card {
        label: b"TEMP",
        unit: b"C",
        accent: 0xFC00,
        full: 5000,
    },
    Card {
        label: b"HUM",
        unit: b"%",
        accent: 0x07FF,
        full: 10000,
    },
    Card {
        label: b"LIGHT",
        unit: b"LX",
        accent: 0xFFE0,
        full: 200_000,
    },
];

/// Entry point. The host calls it once, right after instantiation
/// (docs/abi-spec.md §3.3).
#[unsafe(no_mangle)]
pub extern "C" fn run() {
    log::info("env-monitor start");
    let Ok(screen) = Screen::open(0) else {
        log::error("no display");
        return;
    };
    if screen.format() != Some(PixelFormat::Rgb565) {
        log::error("unknown pixel format");
        return;
    }
    let l = Layout::of(&screen);
    if !l.fits() {
        log::error("screen too small");
        return;
    }
    let Ok(bus) = Bus::open(0, Speed::Standard) else {
        log::error("i2c open failed");
        return;
    };
    if draw_frame(&screen, &l).is_err() || monitor(&screen, &l, &bus).is_err() {
        log::error("display failed");
        return;
    }
    log::info("env-monitor done");
}

/// Reads and shows the sensors until none has answered for `LOST_ROUNDS`
/// rounds. Returns early only when drawing fails.
fn monitor(s: &Screen, l: &Layout, bus: &Bus) -> Result<()> {
    let mut light_ready = false;
    let mut lost = 0;
    loop {
        let (temp, hum) = match sht4x::read(bus) {
            Ok(r) => (
                Some(sht4x::temp_centi(r.raw_t)),
                Some(sht4x::humidity_centi(r.raw_h)),
            ),
            Err(sht4x::Error::Crc) => {
                log::warn("sht40 crc failed");
                (None, None)
            }
            Err(sht4x::Error::Io) => (None, None),
        };
        if !light_ready && veml7700::init(bus).is_ok() {
            light_ready = true;
            time::sleep_ms(veml7700::SETTLE_MS);
        }
        let light = if light_ready {
            veml7700::read(bus).ok().map(veml7700::lux_centi)
        } else {
            None
        };
        light_ready = light.is_some();

        let values = [temp, hum, light];
        log_values(&values);
        for (i, v) in values.iter().enumerate() {
            draw_value(s, l, i, *v)?;
        }
        if values.iter().all(Option::is_none) {
            lost += 1;
        } else {
            lost = 0;
        }
        if lost >= LOST_ROUNDS {
            log::warn("sensors lost");
            draw_status(s, l, None)?;
            return s.present();
        }
        draw_status(s, l, Some((temp.is_some(), light.is_some())))?;
        s.present()?;
        time::sleep_ms(PERIOD_MS);
    }
}

/// Layout derived from the screen size. Three cards stacked between a
/// header band and a status line; in each card the label, the value and the
/// unit share one row, with a bar under it when the card is tall enough.
struct Layout {
    w: u32,
    h: u32,
    /// Scale of the header, labels and units: 2 at 320 px wide, 4 at 640.
    s: u32,
    /// Scale of the values: the largest that fits a card.
    vs: u32,
    status_s: u32,
    margin: u32,
    header_h: u32,
    status_h: u32,
    card_h: u32,
    /// Height of the value row, and of the bar (0: no bar).
    row_h: u32,
    bar_h: u32,
}

impl Layout {
    fn of(screen: &Screen) -> Layout {
        let (w, h) = (screen.width(), screen.height());
        let s = (w / 160).clamp(1, MAX_SCALE);
        let margin = 4 * s;
        let header_h = 8 * s + 2 * margin;
        let status_s = (s / 2).max(1);
        let status_h = 8 * status_s + 2 * margin;
        let card_h = h.saturating_sub(header_h + status_h + 4 * margin) / 3;
        let card_w = w.saturating_sub(2 * margin);

        let fixed = (LABEL_CHARS + UNIT_CHARS) * 8 * s + 4 * margin;
        let mut vs = MAX_VALUE_SCALE.min(3 * s);
        while vs > 1 && (fixed + VALUE_CHARS * 8 * vs > card_w || 8 * vs + 2 * margin > card_h) {
            vs -= 1;
        }
        let row_h = 8 * vs;
        let bar_h = if row_h + 5 * margin <= card_h {
            2 * margin
        } else {
            0
        };
        Layout {
            w,
            h,
            s,
            vs,
            status_s,
            margin,
            header_h,
            status_h,
            card_h,
            row_h,
            bar_h,
        }
    }

    /// Whether a value row fits the cards across and down.
    fn fits(&self) -> bool {
        let across =
            (LABEL_CHARS + UNIT_CHARS) * 8 * self.s + VALUE_CHARS * 8 * self.vs + 6 * self.margin;
        across <= self.w && self.row_h + 2 * self.margin <= self.card_h
    }

    fn card_x(&self) -> u32 {
        self.margin
    }

    fn card_w(&self) -> u32 {
        self.w - 2 * self.margin
    }

    fn card_y(&self, i: usize) -> u32 {
        self.header_h + self.margin + i as u32 * (self.card_h + self.margin)
    }

    /// Top of the value row: the row and the bar centered in the card.
    fn row_y(&self, i: usize) -> u32 {
        let block = if self.bar_h > 0 {
            self.row_h + self.margin + self.bar_h
        } else {
            self.row_h
        };
        self.card_y(i) + (self.card_h - block) / 2
    }

    /// Top of the small text in the value row, so it sits on the row's
    /// bottom line.
    fn small_y(&self, i: usize) -> u32 {
        self.row_y(i) + self.row_h - 8 * self.s
    }

    fn unit_x(&self) -> u32 {
        self.card_x() + self.card_w() - self.margin - UNIT_CHARS * 8 * self.s
    }

    /// Left edge of the value area; values are right-aligned in it.
    fn value_x(&self) -> u32 {
        self.unit_x() - self.margin - VALUE_CHARS * 8 * self.vs
    }

    fn bar_x(&self) -> u32 {
        self.card_x() + self.margin
    }

    fn bar_w(&self) -> u32 {
        self.card_w() - 2 * self.margin
    }
}

/// The part drawn once: background, header, cards with label and unit, and
/// the bar tracks.
fn draw_frame(s: &Screen, l: &Layout) -> Result<()> {
    fill(s, 0, 0, l.w, l.h, BG)?;
    fill(s, 0, 0, l.w, l.header_h, HEADER)?;
    text(s, l, l.margin, l.margin, b"ENV MONITOR", l.s, FG, HEADER)?;

    for (i, c) in CARDS.iter().enumerate() {
        let y = l.card_y(i);
        fill(s, l.card_x(), y, l.card_w(), l.card_h, CARD)?;
        fill(s, l.card_x(), y, l.margin / 2, l.card_h, c.accent)?;
        text(
            s,
            l,
            l.card_x() + l.margin,
            l.small_y(i),
            c.label,
            l.s,
            MUTED,
            CARD,
        )?;
        text(s, l, l.unit_x(), l.small_y(i), c.unit, l.s, c.accent, CARD)?;
    }
    Ok(())
}

/// One card's value, right-aligned, and its bar. `None` shows `--`.
///
/// Every pixel is drawn once per round, with no clear first: the ILI9341
/// backends draw straight to the panel, so a clear would flicker. The glyphs
/// paint their own background, the strip left of the text is filled, and the
/// bar is its filled part plus the remaining track.
fn draw_value(s: &Screen, l: &Layout, i: usize, v: Option<i32>) -> Result<()> {
    let card = &CARDS[i];
    let (x, y) = (l.value_x(), l.row_y(i));
    let area = VALUE_CHARS * 8 * l.vs;

    let mut buf = [0u8; 8];
    let (t, color): (&[u8], u16) = match v {
        Some(v) => {
            let n = value_text(i, v, &mut buf);
            (&buf[..n], FG)
        }
        None => (b"--", MUTED),
    };
    let text_w = t.len() as u32 * 8 * l.vs;
    if text_w < area {
        fill(s, x, y, area - text_w, l.row_h, CARD)?;
    }
    text(s, l, x + area - text_w, y, t, l.vs, color, CARD)?;

    if l.bar_h == 0 {
        return Ok(());
    }
    let (bx, by, bw) = (l.bar_x(), y + l.row_h + l.margin, l.bar_w());
    let px = bar_px(v.unwrap_or(0), card.full, bw);
    if px > 0 {
        fill(s, bx, by, px, l.bar_h, card.accent)?;
    }
    if px < bw {
        fill(s, bx + px, by, bw - px, l.bar_h, TRACK)?;
    }
    Ok(())
}

/// The status line: each sensor's state, or `SENSORS LOST` for `None`.
fn draw_status(s: &Screen, l: &Layout, state: Option<(bool, bool)>) -> Result<()> {
    let top = l.h - l.status_h;
    fill(s, 0, top, l.w, l.status_h, BG)?;
    let (k, y) = (l.status_s, top + l.margin);
    let Some((sht, light)) = state else {
        return text(s, l, l.margin, y, b"SENSORS LOST", k, ERR, BG);
    };
    let mut x = l.margin;
    for (name, ok) in [(b"SHT40:" as &[u8], sht), (b"  VEML7700:", light)] {
        text(s, l, x, y, name, k, MUTED, BG)?;
        x += name.len() as u32 * 8 * k;
        let (t, c): (&[u8], u16) = if ok { (b"OK", OK) } else { (b"--", ERR) };
        text(s, l, x, y, t, k, c, BG)?;
        x += t.len() as u32 * 8 * k;
    }
    Ok(())
}

/// Bar fill in pixels for `v` out of `full`, both in hundredths.
fn bar_px(v: i32, full: i32, width: u32) -> u32 {
    let v = v.clamp(0, full) as u32;
    // width <= 2^16 and full <= 200_000 keep the product within u32.
    width * v / full as u32
}

/// The text shown for card `i`: tenths, except whole lux once the tenths
/// would round to 1000.0 lx, so the text stays within `VALUE_CHARS`.
fn value_text(i: usize, v: i32, out: &mut [u8; 8]) -> usize {
    let decimals = if i == 2 && v >= 99_995 { 0 } else { 1 };
    fixed(v, decimals, out)
}

/// Logs one round as `T=25.63C RH=74.49% LUX=201.60`, `--` for a sensor
/// that did not answer.
fn log_values(v: &[Option<i32>; 3]) {
    const KEYS: [(&[u8], &[u8]); 3] = [(b"T=", b"C"), (b" RH=", b"%"), (b" LUX=", b"")];
    let mut buf = [0u8; 48];
    let mut n = 0;
    for (value, (key, unit)) in v.iter().zip(KEYS) {
        n += put(&mut buf[n..], key);
        match value {
            Some(x) => {
                let mut num = [0u8; 8];
                let k = fixed(*x, 2, &mut num);
                n += put(&mut buf[n..], &num[..k]);
                n += put(&mut buf[n..], unit);
            }
            None => n += put(&mut buf[n..], b"--"),
        }
    }
    // Every byte written above is ASCII.
    if let Ok(t) = core::str::from_utf8(&buf[..n]) {
        log::info(t);
    }
}

/// Copies `src` to the start of `out` and returns its length.
fn put(out: &mut [u8], src: &[u8]) -> usize {
    out[..src.len()].copy_from_slice(src);
    src.len()
}

/// Writes `v` (hundredths) with `decimals` (0..=2) digits after the point,
/// rounded half away from zero, and returns the length.
fn fixed(v: i32, decimals: u32, out: &mut [u8; 8]) -> usize {
    let div = 10i32.pow(2 - decimals);
    let half = div / 2;
    let scaled = if v >= 0 {
        (v + half) / div
    } else {
        -((-v + half) / div)
    };
    let mut n = 0;
    if scaled < 0 {
        out[0] = b'-';
        n = 1;
    }
    let mag = scaled.unsigned_abs();
    let unit = 10u32.pow(decimals);
    n += decimal(mag / unit, &mut out[n..]);
    if decimals > 0 {
        out[n] = b'.';
        n += 1;
        let mut frac = mag % unit;
        for d in (0..decimals).rev() {
            let p = 10u32.pow(d);
            out[n] = b'0' + (frac / p) as u8;
            frac %= p;
            n += 1;
        }
    }
    n
}

/// Writes `v` in decimal at the start of `out` and returns the digit count.
fn decimal(mut v: u32, out: &mut [u8]) -> usize {
    let mut digits = [0u8; 10];
    let mut n = 0;
    loop {
        digits[n] = b'0' + (v % 10) as u8;
        n += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    for i in 0..n {
        out[i] = digits[n - 1 - i];
    }
    n
}

/// `Screen::fill_rect` with an RGB565 color.
fn fill(s: &Screen, x: u32, y: u32, w: u32, h: u32, c: u16) -> Result<()> {
    s.fill_rect(x, y, w, h, u32::from(c))
}

/// Draws `t` at `(x, y)` in the 8x8 font at scale `k`. A glyph larger than
/// `CHUNK` goes in bands of rows. Text that would leave the screen is not
/// drawn.
#[allow(clippy::too_many_arguments)]
fn text(s: &Screen, l: &Layout, x: u32, y: u32, t: &[u8], k: u32, fg: u16, bg: u16) -> Result<()> {
    let side = 8 * k as usize;
    let band = (CHUNK / (side * 2)).clamp(1, side);
    let mut buf = [0u8; CHUNK];
    for (i, &c) in t.iter().enumerate() {
        let gx = x + (i * side) as u32;
        if gx + side as u32 > l.w || y + side as u32 > l.h {
            return Ok(());
        }
        let glyph = font::GLYPHS[font::index_of(c)];
        let mut top = 0;
        while top < side {
            let rows = band.min(side - top);
            for r in 0..rows {
                let bits = glyph[(top + r) / k as usize];
                for px in 0..side {
                    let on = bits & (0x80 >> (px / k as usize)) != 0;
                    let color = if on { fg } else { bg };
                    let at = (r * side + px) * 2;
                    buf[at..at + 2].copy_from_slice(&color.to_be_bytes());
                }
            }
            let bytes = rows * side * 2;
            s.write_rect(gx, y + top as u32, side as u32, rows as u32, &buf[..bytes])?;
            top += rows;
        }
    }
    Ok(())
}

/// Required because the crate is `no_std` (docs/decisions.md A-04).
#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

#[cfg(test)]
mod tests {
    use super::{bar_px, fixed, value_text};

    fn f(v: i32, d: u32) -> std::string::String {
        let mut b = [0u8; 8];
        let n = fixed(v, d, &mut b);
        std::string::String::from_utf8(b[..n].to_vec()).unwrap()
    }

    extern crate std;

    #[test]
    fn fixed_rounds_half_away_from_zero() {
        assert_eq!(f(2563, 2), "25.63");
        assert_eq!(f(2563, 1), "25.6");
        assert_eq!(f(2565, 1), "25.7");
        assert_eq!(f(-1234, 1), "-12.3");
        assert_eq!(f(-1235, 1), "-12.4");
        assert_eq!(f(-4, 1), "0.0");
        assert_eq!(f(5, 2), "0.05");
        assert_eq!(f(440_395, 0), "4404");
    }

    #[test]
    fn values_stay_within_five_characters() {
        let mut b = [0u8; 8];
        for (i, v) in [
            (0, -4500),
            (0, 13000),
            (1, 10000),
            (2, 99_994),
            (2, 99_995),
            (2, 440_395),
        ] {
            assert!(value_text(i, v, &mut b) <= 5, "card {i}, value {v}");
        }
    }

    #[test]
    fn bar_is_clamped_to_its_width() {
        assert_eq!(bar_px(-100, 5000, 600), 0);
        assert_eq!(bar_px(2500, 5000, 600), 300);
        assert_eq!(bar_px(9000, 5000, 600), 600);
    }
}
