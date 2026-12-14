//! Orbit Defense: a top-down shooter on an Adafruit Mini I2C Gamepad, shown
//! through `wasmicon:device/display`. A base in the middle of the field is
//! attacked from all four sides; the rules are in `game.rs`.
//!
//! Controls: the stick flies the ship (speed follows the push); A, B, X and
//! Y fire right, down, up and left, the side each button sits on; Select
//! changes the weapon (normal, rapid, spread); Start starts and pauses.
//!
//! - The pad sits on `i2c.bus` 0 at 0x50. Each frame reads it once (three
//!   reads, in the order of `gamepad.rs`), steps the game one frame, then
//!   draws what changed and calls `present`.
//! - A frame is `FRAME_US`; a frame that takes longer slows the game rather
//!   than skipping steps, so the same inputs always give the same game.
//! - Each object is erased where it was and drawn where it is, only when it
//!   moved: every host call costs interpreter time on the board, and the
//!   ILI9341 backends draw straight to the panel.
//! - After `LOST_FRAMES` frames in a row without a reading, `run` shows
//!   `PAD LOST` over the field and returns. On the host this is how a run
//!   ends: the I2C replay runs out and every read is `nack`.

#![no_std]

mod font;
mod game;
mod gamepad;

use game::{BASE, BULLET, Game, Kind, MAX_BULLETS, MAX_ENEMIES, Phase, SHIP, SUB};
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
/// World pixels across the narrower side of the field, at least: the
/// Tab5's field is drawn at 3x.
const WORLD_MIN: u32 = 180;

const BG: u16 = 0x0003;
const HUD: u16 = 0x18C6;
const FRAME: u16 = 0x2967;
const FG: u16 = 0xFFFF;
const MUTED: u16 = 0x9CF3;
const BAND: u16 = 0x0000;
const ALERT: u16 = 0xFD20;
const SHIP_COLOR: u16 = 0x5E7F;
const SHIP_CORE: u16 = 0xFFFF;
const SHOT: u16 = 0xFFE8;
const GRUNT: u16 = 0xF9A6;
const RUNNER: u16 = 0xFDC0;
/// A tank's color by hit points left (1..=3).
const TANK: [u16; 3] = [0xC8DF, 0xA01B, 0x7816];
/// The base's color by hit points left (1..=5).
const BASE_COLORS: [u16; 5] = [0xF800, 0xFC00, 0xFFE0, 0x9FE0, 0x07E8];

/// Largest `write_rect` in bytes, as in apps/env-monitor-rs.
const CHUNK: usize = 32 * 32 * 2;
/// Characters of each HUD line, padded so a shorter value covers a longer
/// one.
const HUD_CHARS: u32 = 22;

/// Entry point. The host calls it once, right after instantiation
/// (docs/abi-spec.md §3.3).
#[unsafe(no_mangle)]
pub extern "C" fn run() {
    log::info("orbit-defense start");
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
    log::info("orbit-defense done");
}

/// The frame loop. Returns when the pad has been gone for `LOST_FRAMES`, or
/// early when drawing fails.
fn play(s: &Screen, l: &Layout, bus: &Bus) -> Result<()> {
    let mut game = Game::new(l.world_w as i32, l.world_h as i32);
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
    if ev.wave_up {
        let mut b = Line::new();
        b.s(b"wave ").n(g.wave).s(b" score ").n(g.score);
        log::info(b.as_str());
    }
    if ev.over {
        let mut b = Line::new();
        b.s(b"game over score ").n(g.score).s(b" wave ").n(g.wave);
        log::info(b.as_str());
    }
}

/// Positions derived from the screen size: a two-line HUD on top, the
/// field under it. The field is drawn at `k` screen pixels per world pixel.
struct Layout {
    w: u32,
    h: u32,
    /// Text scale.
    s: u32,
    m: u32,
    hud_h: u32,
    /// Field's top-left corner and the drawing scale.
    fx: u32,
    fy: u32,
    k: u32,
    world_w: u32,
    world_h: u32,
}

impl Layout {
    fn of(w: u32, h: u32) -> Layout {
        let s = (w.min(h) / 240).clamp(1, 4);
        let m = 4 * s;
        let hud_h = 2 * 8 * s + 3 * m;
        let field_w = w.saturating_sub(2 * m);
        let field_h = h.saturating_sub(hud_h + m);
        let k = (field_w.min(field_h) / WORLD_MIN).max(1);
        let (world_w, world_h) = (field_w / k, field_h / k);
        Layout {
            w,
            h,
            s,
            m,
            hud_h,
            fx: (w - world_w * k) / 2,
            fy: hud_h,
            k,
            world_w,
            world_h,
        }
    }

    fn fits(&self) -> bool {
        let line = 8 * self.s;
        self.world_w >= 4 * BASE as u32
            && self.world_h >= 4 * BASE as u32
            && self.m + HUD_CHARS * line <= self.w
            && self.band_scale() >= 1
    }

    fn field_w(&self) -> u32 {
        self.world_w * self.k
    }

    fn field_h(&self) -> u32 {
        self.world_h * self.k
    }

    /// Text scale of the overlay band: twice the HUD's, or smaller so that
    /// the longest message fits the field.
    fn band_scale(&self) -> u32 {
        let longest = 11 * 8;
        (2 * self.s).min(self.field_w().saturating_sub(2 * self.m) / longest)
    }

    /// A world rectangle (sub-pixel position, side in world pixels) on the
    /// screen.
    fn rect(&self, x: i32, y: i32, side: i32) -> Rect {
        let px = |v: i32| (v / SUB).max(0) as u32;
        let (wx, wy) = (px(x).min(self.world_w - 1), px(y).min(self.world_h - 1));
        let side = side as u32;
        let ww = side.min(self.world_w - wx);
        let wh = side.min(self.world_h - wy);
        Rect {
            x: self.fx + wx * self.k,
            y: self.fy + wy * self.k,
            w: ww * self.k,
            h: wh * self.k,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Rect {
    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

/// An object as drawn: where, and in which color (which carries a tank's
/// or the base's hit points).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Sprite {
    r: Rect,
    color: u16,
}

/// What is on the screen, so that a frame draws only the differences.
struct View {
    ship: Option<Sprite>,
    base: Option<Sprite>,
    bullets: [Option<Sprite>; MAX_BULLETS],
    enemies: [Option<Sprite>; MAX_ENEMIES],
    overlay: Option<&'static [u8]>,
    hud: Option<(u32, u32, u8, u8, &'static [u8])>,
    /// The two HUD lines as drawn; 0 never matches a character.
    lines: [[u8; LINE_MAX]; 2],
}

impl View {
    fn new() -> View {
        View {
            ship: None,
            base: None,
            bullets: [None; MAX_BULLETS],
            enemies: [None; MAX_ENEMIES],
            overlay: None,
            hud: None,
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
            // The band covered part of the field: clear it and draw every
            // object again.
            fill(s, l.fx, l.fy, l.field_w(), l.field_h(), BG)?;
            *self = View {
                hud: self.hud,
                lines: self.lines,
                ..View::new()
            };
        }
        // Under a band that stays up nothing is drawn: the blinking ship
        // would cut into it.
        if overlay.is_none() || overlay != self.overlay {
            self.draw_objects(s, l, g)?;
        }
        if overlay != self.overlay {
            if let Some(t) = overlay {
                draw_band(s, l, t)?;
            }
            self.overlay = overlay;
        }
        self.draw_hud(s, l, g)
    }

    fn draw_objects(&mut self, s: &Screen, l: &Layout, g: &Game) -> Result<()> {
        let playing = g.phase != Phase::Title;
        // Where everything is now.
        let mut bullets = [None; MAX_BULLETS];
        let mut enemies = [None; MAX_ENEMIES];
        if playing {
            for (i, b) in g.bullets.iter().enumerate() {
                bullets[i] = b.map(|b| Sprite {
                    r: l.rect(b.x, b.y, BULLET),
                    color: SHOT,
                });
            }
            for (i, e) in g.enemies.iter().enumerate() {
                enemies[i] = e.map(|e| Sprite {
                    r: l.rect(e.x, e.y, e.kind.size()),
                    color: enemy_color(e.kind, e.hp),
                });
            }
        }
        // The ship blinks while it is safe after a hit.
        let ship = (g.safe == 0 || (g.frame / 4) % 2 == 0).then(|| Sprite {
            r: l.rect(g.ship_x, g.ship_y, SHIP),
            color: SHIP_COLOR,
        });
        let (bx, by) = g.base_pos();
        let base = Some(Sprite {
            r: l.rect(bx * SUB, by * SUB, BASE),
            color: BASE_COLORS[g.base_hp.clamp(1, 5) as usize - 1],
        });

        // Erase everything that moved or changed, then draw it again. An
        // erase can cut into the ship or the base, which then gets drawn
        // again too; a bullet or an enemy is redrawn on its next move.
        let mut erased: [Option<Rect>; MAX_BULLETS + MAX_ENEMIES + 1] =
            [None; MAX_BULLETS + MAX_ENEMIES + 1];
        let mut n = 0;
        let pairs = self
            .bullets
            .iter()
            .zip(bullets.iter())
            .chain(self.enemies.iter().zip(enemies.iter()))
            .chain(core::iter::once((&self.ship, &ship)));
        for (old, new) in pairs {
            if old != new {
                if let Some(o) = old {
                    fill(s, o.r.x, o.r.y, o.r.w, o.r.h, BG)?;
                    erased[n] = Some(o.r);
                    n += 1;
                }
            }
        }
        let hit = |r: &Option<Sprite>| {
            r.is_some_and(|sp| erased[..n].iter().flatten().any(|e| e.overlaps(&sp.r)))
        };
        if hit(&self.base) {
            self.base = None;
        }
        if hit(&self.ship) && self.ship == ship {
            self.ship = None;
        }
        for (old, new) in self.bullets.iter_mut().zip(bullets.iter()) {
            if old != new {
                draw_sprite(s, new, false)?;
                *old = *new;
            }
        }
        for (old, new) in self.enemies.iter_mut().zip(enemies.iter()) {
            if old != new {
                draw_sprite(s, new, false)?;
                *old = *new;
            }
        }
        if self.base != base {
            draw_sprite(s, &base, true)?;
            self.base = base;
        }
        if self.ship != ship {
            draw_sprite(s, &ship, true)?;
            self.ship = ship;
        }
        Ok(())
    }

    fn draw_hud(&mut self, s: &Screen, l: &Layout, g: &Game) -> Result<()> {
        let hud = (g.score, g.wave, g.base_hp, g.lives, g.weapon.name());
        if self.hud == Some(hud) {
            return Ok(());
        }
        let k = l.s;
        let mut a = Line::new();
        a.s(b"SCORE ").n(g.score).s(b"  WAVE ").n(g.wave);
        let [la, lb] = &mut self.lines;
        text_changed(s, l, l.m, l.m, a.pad(HUD_CHARS), la, k, FG, HUD)?;
        let mut b = Line::new();
        b.s(b"BASE ").n(u32::from(g.base_hp));
        b.s(b" LIVES ").n(u32::from(g.lives));
        b.s(b" ").s(g.weapon.name());
        let y = 2 * l.m + 8 * k;
        text_changed(s, l, l.m, y, b.pad(HUD_CHARS), lb, k, MUTED, HUD)?;
        self.hud = Some(hud);
        Ok(())
    }
}

fn enemy_color(kind: Kind, hp: u8) -> u16 {
    match kind {
        Kind::Grunt => GRUNT,
        Kind::Runner => RUNNER,
        Kind::Tank => TANK[hp.clamp(1, 3) as usize - 1],
    }
}

/// A sprite as a filled square; with `core`, a bright square in its middle
/// (the ship's cockpit, the base's reactor).
fn draw_sprite(s: &Screen, sp: &Option<Sprite>, core: bool) -> Result<()> {
    let Some(sp) = sp else { return Ok(()) };
    let r = sp.r;
    fill(s, r.x, r.y, r.w, r.h, sp.color)?;
    if core && r.w >= 4 && r.h >= 4 {
        let (cw, ch) = (r.w / 3, r.h / 3);
        fill(s, r.x + cw, r.y + ch, cw, ch, SHIP_CORE)?;
    }
    Ok(())
}

/// The part drawn once: HUD band and the field with a frame round it.
fn draw_frame(s: &Screen, l: &Layout) -> Result<()> {
    fill(s, 0, 0, l.w, l.h, FRAME)?;
    fill(s, 0, 0, l.w, l.hud_h, HUD)?;
    fill(s, l.fx, l.fy, l.field_w(), l.field_h(), BG)
}

/// A dark band across the field with `t` centered in it, a quarter of the
/// way down so that it leaves the base in sight.
fn draw_band(s: &Screen, l: &Layout, t: &[u8]) -> Result<()> {
    let k = l.band_scale();
    let hgt = 8 * k + 2 * l.m;
    let y = l.fy + (l.field_h() / 2 - hgt) / 2;
    fill(s, l.fx, y, l.field_w(), hgt, BAND)?;
    let tw = t.len() as u32 * 8 * k;
    let x = l.fx + l.field_w().saturating_sub(tw) / 2;
    let color = if t == b"PRESS START" { FG } else { ALERT };
    text(s, l, x, y + l.m, t, k, color, BAND)
}

/// `Screen::fill_rect` with an RGB565 color. An empty rectangle draws
/// nothing (the display refuses one).
fn fill(s: &Screen, x: u32, y: u32, w: u32, h: u32, c: u16) -> Result<()> {
    if w == 0 || h == 0 {
        return Ok(());
    }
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
    use super::{Layout, WORLD_MIN};

    #[test]
    fn both_screen_shapes_fit() {
        for (w, h) in [(720, 1280), (360, 640), (320, 240), (240, 320)] {
            assert!(Layout::of(w, h).fits(), "{w}x{h}");
        }
    }

    #[test]
    fn the_tab5_field_is_scaled_up() {
        let l = Layout::of(720, 1280);
        assert_eq!(l.k, 3);
        assert!(l.world_w >= WORLD_MIN && l.world_w * l.k <= 720);
        assert!(l.fy + l.world_h * l.k <= 1280);
    }

    #[test]
    fn rectangles_stay_on_the_field() {
        let l = Layout::of(320, 240);
        let r = l.rect(-100, 10_000_000, 8);
        assert!(r.x >= l.fx && r.y + r.h <= l.fy + l.world_h * l.k);
        assert!(r.w > 0 && r.h > 0);
    }
}
