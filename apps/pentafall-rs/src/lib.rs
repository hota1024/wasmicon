//! Pentafall: a falling-block puzzle with pentominoes in a well that wraps
//! around, played on an Adafruit Mini I2C Gamepad and shown through
//! `wasmicon:device/display`. The rules are in `game.rs`.
//!
//! Controls: the stick moves the piece left and right (a full push repeats
//! faster) and down drops it faster; A turns it clockwise, B
//! counter-clockwise; X drops it at once; Y holds it; Select switches the
//! preview between one and three pieces; Start starts and pauses.
//!
//! - The pad sits on `i2c.bus` 0 at 0x50. Each frame reads it once (three
//!   reads, in the order of `gamepad.rs`), steps the game one frame, then
//!   draws what changed and calls `present`.
//! - A frame is `FRAME_US`; a frame that takes longer slows the game rather
//!   than skipping steps, so the same inputs always give the same game.
//! - Only changed cells are drawn: every host call costs interpreter time
//!   on the board, and the ILI9341 backends draw straight to the panel.
//! - After `LOST_FRAMES` frames in a row without a reading, `run` shows
//!   `PAD LOST` over the well and returns. On the host this is how a run
//!   ends: the I2C replay runs out and every read is `nack`.

#![no_std]

mod font;
mod game;
mod gamepad;

use game::{COLS, Cell, Game, NEXT_MAX, Phase, ROWS};
use gamepad::Input;
use wasmicon_hal::display::{PixelFormat, Screen};
use wasmicon_hal::i2c::{Bus, Speed};
use wasmicon_hal::{ErrorCode, log, time};

type Result<T> = core::result::Result<T, ErrorCode>;

/// One frame: 30 frames a second when the board keeps up.
const FRAME_US: u64 = 33_333;
/// Frames in a row without a pad reading before `run` returns (3 s).
const LOST_FRAMES: u32 = 90;
/// Frames in a row without a reading before `NO GAMEPAD` shows: one
/// failed transfer should not flash the band and redraw the screen.
const MISSING_FRAMES: u32 = 5;

const BG: u16 = 0x0861;
const HEADER: u16 = 0x2945;
const WELL: u16 = 0x10A2;
const GRID: u16 = 0x0841;
const EDGE: u16 = 0x5ADF;
const FG: u16 = 0xFFFF;
const MUTED: u16 = 0x9CF3;
const BAND: u16 = 0x0000;
const ALERT: u16 = 0xFD20;

/// Piece colors, index `color - 1`. The game's own palette.
const COLORS: [u16; game::COLORS as usize] = [
    0xE8E4, // I: red
    0xFFE0, // X: yellow
    0x7E0F, // T: green
    0x2D7F, // U: blue
    0xF81F, // V: magenta
    0x07FF, // W: cyan
    0xFC60, // Z: orange
    0xB5B6, // F: silver
    0x9A1F, // L: violet
    0xAFE5, // P: lime
    0xFB96, // N: pink
    0x5D1C, // Y: steel
];

/// Largest `write_rect` in bytes, as in apps/env-monitor-rs.
const CHUNK: usize = 32 * 32 * 2;
/// Characters of each info line, padded so a shorter value covers a longer
/// one.
const INFO_CHARS: u32 = 13;
/// Width of the `HOLD` label at scale 1, so `NEXT` starts after it.
const LABEL_W: u32 = 4 * 8 + 4;

/// Entry point. The host calls it once, right after instantiation
/// (docs/abi-spec.md §3.3).
#[unsafe(no_mangle)]
pub extern "C" fn run() {
    log::info("pentafall start");
    let Ok(screen) = Screen::open(0) else {
        log::error("no display");
        return;
    };
    if screen.format() != Some(PixelFormat::Rgb565) {
        log::error("unknown pixel format");
        return;
    }
    let l = Layout::of(screen.width(), screen.height());
    if !l.fits() {
        log::error("screen too small");
        return;
    }
    let Ok(bus) = Bus::open(0, Speed::Fast) else {
        log::error("i2c open failed");
        return;
    };
    if draw_frame(&screen, &l).is_err() || play(&screen, &l, &bus).is_err() {
        log::error("display failed");
        return;
    }
    log::info("pentafall done");
}

/// The frame loop. Returns when the pad has been gone for `LOST_FRAMES`, or
/// early when drawing fails.
fn play(s: &Screen, l: &Layout, bus: &Bus) -> Result<()> {
    let mut game = Game::new();
    let mut view = View::new();
    let mut input = Input::default();
    let mut ready = false;
    let mut lost = 0;
    loop {
        let t0 = time::now_us();
        // A replugged pad has lost its pin setup, so set it up again after
        // any failed reading.
        if !ready {
            ready = gamepad::init(bus).is_ok();
        }
        let reading = if ready { gamepad::read(bus) } else { None };
        match reading {
            Some(state) => {
                lost = 0;
                input.prev = input.now;
                input.now = state;
                let ev = game.step(&input);
                log_events(&game, &ev);
            }
            None => {
                ready = false;
                lost += 1;
                if lost >= LOST_FRAMES {
                    log::warn("gamepad lost");
                    view.draw(s, l, &game, Some(b"PAD LOST"))?;
                    return s.present();
                }
            }
        }
        let overlay: Option<&[u8]> = if lost >= MISSING_FRAMES {
            Some(b"NO GAMEPAD")
        } else {
            match game.phase {
                Phase::Title => Some(b"PRESS START"),
                Phase::Paused => Some(b"PAUSED"),
                Phase::Over => Some(b"GAME OVER"),
                Phase::Playing => None,
            }
        };
        view.draw(s, l, &game, overlay)?;
        s.present()?;
        let spent = time::now_us().saturating_sub(t0);
        if spent < FRAME_US {
            time::sleep_us((FRAME_US - spent) as u32);
        }
    }
}

fn log_events(g: &Game, ev: &game::Events) {
    if ev.started {
        log::info("game start");
    }
    if ev.cleared > 0 {
        let mut b = Line::new();
        b.s(b"cleared ")
            .n(u32::from(ev.cleared))
            .s(b" score ")
            .n(g.score);
        log::info(b.as_str());
    }
    if ev.over {
        let mut b = Line::new();
        b.s(b"game over score ").n(g.score).s(b" lines ").n(g.lines);
        log::info(b.as_str());
    }
}

/// Positions derived from the screen size. Portrait screens (the Tab5's
/// 720x1280) put the hold, preview and score under the well; landscape
/// ones (a 320x240 ILI9341) put them to its right.
struct Layout {
    w: u32,
    h: u32,
    /// Text scale of the header and the overlay band.
    s: u32,
    /// Text scale of the info area.
    ts: u32,
    m: u32,
    header_h: u32,
    /// Width of the strips that mark the wrapping sides.
    edge: u32,
    /// Cell side and the well's top-left corner.
    c: u32,
    bx: u32,
    by: u32,
    /// Cell side in the hold and preview boxes, and their positions.
    mc: u32,
    label_y: u32,
    boxes_y: u32,
    hold_x: u32,
    next_x: u32,
    next_step: u32,
    text_x: u32,
    text_y: u32,
}

impl Layout {
    fn of(w: u32, h: u32) -> Layout {
        let portrait = h >= w;
        let s = if portrait { w / 160 } else { h / 120 }.clamp(1, 4);
        let m = 4 * s;
        let header_h = 8 * s + 2 * m;
        let edge = 2 * s;
        if portrait {
            let ts = s;
            let across = w.saturating_sub(2 * m + 2 * edge) / COLS as u32;
            let down = h.saturating_sub(header_h + 24 * ts + 5 * m) * 2 / (2 * ROWS as u32 + 5);
            let c = across.min(down);
            let mc = c / 2;
            let bx = w.saturating_sub(COLS as u32 * c) / 2;
            let by = header_h + m;
            let label_y = by + ROWS as u32 * c + m;
            let boxes_y = label_y + 8 * ts + m / 2;
            Layout {
                w,
                h,
                s,
                ts,
                m,
                header_h,
                edge,
                c,
                bx,
                by,
                mc,
                label_y,
                boxes_y,
                hold_x: bx,
                next_x: bx + (5 * mc).max(LABEL_W * ts) + 2 * m,
                next_step: 5 * mc + m / 2,
                text_x: bx,
                text_y: boxes_y + 5 * mc + m,
            }
        } else {
            let ts = (s / 2).max(1);
            let down = h.saturating_sub(header_h + 2 * m) / ROWS as u32;
            let across = (w * 3 / 5).saturating_sub(2 * m + 2 * edge) / COLS as u32;
            let c = across.min(down);
            let mc = (c * 2 / 3).max(3);
            let bx = m + edge;
            let by = header_h + m;
            let info_x = bx + COLS as u32 * c + edge + 2 * m;
            let label_y = by;
            let boxes_y = label_y + 8 * ts + m / 2;
            Layout {
                w,
                h,
                s,
                ts,
                m,
                header_h,
                edge,
                c,
                bx,
                by,
                mc,
                label_y,
                boxes_y,
                hold_x: info_x,
                next_x: info_x + (5 * mc).max(LABEL_W * ts) + m,
                next_step: 5 * mc + m / 2,
                text_x: info_x,
                text_y: boxes_y + 5 * mc + m,
            }
        }
    }

    fn fits(&self) -> bool {
        let line = 8 * self.ts;
        self.c >= 4
            && self.by + ROWS as u32 * self.c <= self.h
            && self.bx + COLS as u32 * self.c + self.edge <= self.w
            && self.next_x + NEXT_MAX as u32 * self.next_step <= self.w
            && self.text_x + INFO_CHARS * line <= self.w
            && self.text_y + 2 * line + self.m / 2 <= self.h
            && self.band_scale() >= 1
    }

    fn well_w(&self) -> u32 {
        COLS as u32 * self.c
    }

    fn well_h(&self) -> u32 {
        ROWS as u32 * self.c
    }

    /// Text scale of the overlay band: the header's, or smaller so that
    /// the longest message fits the well.
    fn band_scale(&self) -> u32 {
        let longest = 11 * 8;
        self.s
            .min(self.well_w().saturating_sub(2 * self.m) / longest)
    }

    fn band_h(&self) -> u32 {
        8 * self.band_scale() + 2 * self.m
    }

    fn band_y(&self) -> u32 {
        self.by + (self.well_h() - self.band_h()) / 2
    }
}

/// What is on the screen, so that a frame draws only the differences.
struct View {
    /// Cell colors drawn; `DIRTY` forces a redraw.
    cells: [[Cell; COLS]; ROWS],
    overlay: Option<&'static [u8]>,
    hold: Option<Option<u8>>,
    next: [Option<u8>; NEXT_MAX],
    info: Option<(u32, u32, u32)>,
    /// The two info lines as drawn; 0 never matches a character.
    lines: [[u8; LINE_MAX]; 2],
}

const DIRTY: Cell = 0xFF;

impl View {
    fn new() -> View {
        View {
            cells: [[DIRTY; COLS]; ROWS],
            overlay: None,
            hold: None,
            next: [None; NEXT_MAX],
            info: None,
            lines: [[0; LINE_MAX]; 2],
        }
    }

    fn draw(
        &mut self,
        s: &Screen,
        l: &Layout,
        g: &Game,
        overlay: Option<&'static [u8]>,
    ) -> Result<()> {
        if overlay != self.overlay && self.overlay.is_some() {
            // The band covered part of the well: draw the well again.
            self.cells = [[DIRTY; COLS]; ROWS];
        }
        // While a band is up the well does not change, so the cells are
        // brought up to date first and the band drawn over them.
        self.draw_cells(s, l, g)?;
        if overlay != self.overlay {
            if let Some(t) = overlay {
                draw_band(s, l, t)?;
            }
            self.overlay = overlay;
        }
        self.draw_side(s, l, g)
    }

    fn draw_cells(&mut self, s: &Screen, l: &Layout, g: &Game) -> Result<()> {
        let mut want = if g.phase == Phase::Title {
            [[0; COLS]; ROWS]
        } else {
            g.well
        };
        if matches!(g.phase, Phase::Playing | Phase::Paused) {
            let color = game::color_of(g.piece.kind);
            for (col, row) in g.piece.cells() {
                if row >= 0 {
                    want[row as usize][col] = color;
                }
            }
        }
        for (r, row) in want.iter().enumerate() {
            for (c, &cell) in row.iter().enumerate() {
                if self.cells[r][c] != cell {
                    let x = l.bx + c as u32 * l.c;
                    let y = l.by + r as u32 * l.c;
                    draw_cell(s, x, y, l.c, cell, WELL)?;
                    self.cells[r][c] = cell;
                }
            }
        }
        Ok(())
    }

    /// Hold, preview and score, each only when it changed.
    fn draw_side(&mut self, s: &Screen, l: &Layout, g: &Game) -> Result<()> {
        let title = g.phase == Phase::Title;
        let hold = if title { None } else { g.hold };
        if self.hold != Some(hold) {
            draw_mini(s, l, l.hold_x, hold)?;
            self.hold = Some(hold);
        }
        for i in 0..NEXT_MAX {
            let k = if title || i >= g.next_shown {
                None
            } else {
                Some(g.next[i])
            };
            // `Some(SHAPE_COUNT)` marks a box drawn empty.
            let shown = Some(k.unwrap_or(game::SHAPE_COUNT));
            if self.next[i] != shown {
                draw_mini(s, l, l.next_x + i as u32 * l.next_step, k)?;
                self.next[i] = shown;
            }
        }
        let info = (g.score, g.level(), g.lines);
        if self.info != Some(info) {
            let k = l.ts;
            let mut a = Line::new();
            a.s(b"SCORE ").n(g.score);
            let [la, lb] = &mut self.lines;
            text_changed(s, l, l.text_x, l.text_y, a.pad(INFO_CHARS), la, k, FG, BG)?;
            let mut b = Line::new();
            b.s(b"LV ").n(g.level()).s(b" LINES ").n(g.lines);
            let y = l.text_y + 8 * k + l.m / 2;
            text_changed(s, l, l.text_x, y, b.pad(INFO_CHARS), lb, k, MUTED, BG)?;
            self.info = Some(info);
        }
        Ok(())
    }
}

/// The part drawn once: background, header, the well's frame and labels.
fn draw_frame(s: &Screen, l: &Layout) -> Result<()> {
    fill(s, 0, 0, l.w, l.h, BG)?;
    fill(s, 0, 0, l.w, l.header_h, HEADER)?;
    text(s, l, l.m, l.m, b"PENTAFALL", l.s, FG, HEADER)?;
    // Dashed strips on both sides: the well continues past them.
    let dash = l.c / 2;
    let mut y = l.by;
    while y < l.by + l.well_h() {
        let hgt = dash.min(l.by + l.well_h() - y);
        fill(s, l.bx - l.edge, y, l.edge, hgt, EDGE)?;
        fill(s, l.bx + l.well_w(), y, l.edge, hgt, EDGE)?;
        y += 2 * dash;
    }
    text(s, l, l.hold_x, l.label_y, b"HOLD", l.ts, MUTED, BG)?;
    text(s, l, l.next_x, l.label_y, b"NEXT", l.ts, MUTED, BG)?;
    Ok(())
}

/// One cell of side `c`: a 1-pixel grid line round it, a lighter strip on
/// top for a filled cell.
fn draw_cell(s: &Screen, x: u32, y: u32, c: u32, cell: Cell, empty: u16) -> Result<()> {
    fill(s, x, y, c, c, GRID)?;
    if cell == 0 {
        return fill(s, x + 1, y + 1, c - 2, c - 2, empty);
    }
    let color = COLORS[cell as usize - 1];
    fill(s, x + 1, y + 1, c - 2, c - 2, color)?;
    let strip = (c / 6).max(1);
    fill(s, x + 1, y + 1, c - 2, strip, lighten(color))
}

/// A 5x5 box of small cells with shape `k` in it, or empty.
fn draw_mini(s: &Screen, l: &Layout, x: u32, k: Option<u8>) -> Result<()> {
    let side = 5 * l.mc;
    fill(s, x, l.boxes_y, side, side, WELL)?;
    let Some(k) = k else { return Ok(()) };
    let color = game::color_of(k);
    for (cx, cy) in game::cells(k, 0) {
        let px = x + cx as u32 * l.mc;
        let py = l.boxes_y + cy as u32 * l.mc;
        draw_cell(s, px, py, l.mc, color, WELL)?;
    }
    Ok(())
}

/// A dark band across the middle of the well with `t` centered in it.
fn draw_band(s: &Screen, l: &Layout, t: &[u8]) -> Result<()> {
    let (y, hgt) = (l.band_y(), l.band_h());
    fill(s, l.bx, y, l.well_w(), hgt, BAND)?;
    let k = l.band_scale();
    let tw = t.len() as u32 * 8 * k;
    let x = l.bx + l.well_w().saturating_sub(tw) / 2;
    let color = if t == b"PRESS START" { FG } else { ALERT };
    text(s, l, x, y + l.m, t, k, color, BAND)
}

/// Halfway between `c` and white, per channel.
fn lighten(c: u16) -> u16 {
    let r = (c >> 11) & 0x1F;
    let g = (c >> 5) & 0x3F;
    let b = c & 0x1F;
    (((r + 0x1F) / 2) << 11) | (((g + 0x3F) / 2) << 5) | ((b + 0x1F) / 2)
}

/// `Screen::fill_rect` with an RGB565 color.
fn fill(s: &Screen, x: u32, y: u32, w: u32, h: u32, c: u16) -> Result<()> {
    s.fill_rect(x, y, w, h, u32::from(c))
}

/// Draws `t` at `(x, y)` in the 8x8 font at scale `k`, as in
/// apps/env-monitor-rs. Text that would leave the screen is not drawn.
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

/// Draws the characters of `t` that differ from `old`, the line drawn
/// there before, and records them. Rendering a glyph is the costliest thing
/// a frame does on the board, and a score changes one digit at a time.
#[allow(clippy::too_many_arguments)]
fn text_changed(
    s: &Screen,
    l: &Layout,
    x: u32,
    y: u32,
    t: &[u8],
    old: &mut [u8; LINE_MAX],
    k: u32,
    fg: u16,
    bg: u16,
) -> Result<()> {
    for (i, &c) in t.iter().enumerate().take(LINE_MAX) {
        if old[i] != c {
            text(s, l, x + i as u32 * 8 * k, y, &t[i..=i], k, fg, bg)?;
            old[i] = c;
        }
    }
    Ok(())
}

/// Longest line `text_changed` keeps.
const LINE_MAX: usize = 24;

/// A short ASCII line built without allocation.
struct Line {
    buf: [u8; 48],
    len: usize,
}

impl Line {
    fn new() -> Line {
        Line {
            buf: [b' '; 48],
            len: 0,
        }
    }

    fn s(&mut self, t: &[u8]) -> &mut Line {
        let n = t.len().min(self.buf.len() - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&t[..n]);
        self.len += n;
        self
    }

    fn n(&mut self, mut v: u32) -> &mut Line {
        let mut digits = [0u8; 10];
        let mut k = 0;
        loop {
            digits[k] = b'0' + (v % 10) as u8;
            k += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        for i in (0..k).rev() {
            self.s(&[digits[i]]);
        }
        self
    }

    /// The line padded with spaces to `chars`.
    fn pad(&self, chars: u32) -> &[u8] {
        &self.buf[..self.len.max(chars as usize)]
    }

    fn as_str(&self) -> &str {
        // Every byte written is ASCII.
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

/// Required because the crate is `no_std` (docs/decisions.md A-04).
#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

#[cfg(test)]
mod tests {
    use super::{Layout, lighten};

    #[test]
    fn both_screen_shapes_fit() {
        for (w, h) in [(720, 1280), (360, 640), (320, 240), (240, 320)] {
            assert!(Layout::of(w, h).fits(), "{w}x{h}");
        }
    }

    #[test]
    fn the_tab5_well_is_large() {
        let l = Layout::of(720, 1280);
        assert!(l.c >= 40, "cell {}", l.c);
        assert!(l.text_y + 16 * l.ts <= 1280);
    }

    #[test]
    fn lighten_goes_toward_white() {
        assert_eq!(lighten(0x0000), 0x7BEF);
        assert_eq!(lighten(0xFFFF), 0xFFFF);
    }
}
