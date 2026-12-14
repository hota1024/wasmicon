//! Orbit Defense's rules, with no drawing and no I/O, so they are
//! unit-tested on the host.
//!
//! A base sits in the middle of the field and enemies come at it from all
//! four sides. The player flies a ship with the stick and fires toward the
//! side of the pad each face button sits on: A right, B down, X up, Y left.
//! Two buttons held fire both ways at once.
//!
//! Positions are in world pixels times `SUB` (fixed point). The world is
//! the field divided by the drawing scale, so the game plays the same on
//! the Tab5 and on a small panel. Time is counted in frames: `step` is one
//! frame, and the same inputs give the same game.

use crate::gamepad::{A, B, Input, SELECT, START, X, Y};

/// Sub-pixel steps per world pixel.
pub const SUB: i32 = 16;
pub const MAX_BULLETS: usize = 24;
pub const MAX_ENEMIES: usize = 16;

pub const SHIP: i32 = 8;
pub const BULLET: i32 = 3;
pub const BASE: i32 = 16;

const SHIP_SPEED: i32 = 3 * SUB;
const BULLET_SPEED: i32 = 6 * SUB;
/// Sideways speed of the outer shots of the spread.
const SPREAD_SIDE: i32 = 2 * SUB;
const DEAD_ZONE: i32 = 80;
const BASE_HP: u8 = 5;
const LIVES: u8 = 3;
/// Frames the ship cannot be hit after a hit.
const SAFE_FRAMES: u16 = 60;
const KILLS_PER_WAVE: u32 = 15;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Title,
    Playing,
    Paused,
    Over,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Weapon {
    Normal,
    Rapid,
    Spread,
}

impl Weapon {
    fn cooldown(self) -> u8 {
        match self {
            Weapon::Normal => 8,
            Weapon::Rapid => 4,
            Weapon::Spread => 12,
        }
    }

    fn next(self) -> Weapon {
        match self {
            Weapon::Normal => Weapon::Rapid,
            Weapon::Rapid => Weapon::Spread,
            Weapon::Spread => Weapon::Normal,
        }
    }

    #[must_use]
    pub fn name(self) -> &'static [u8] {
        match self {
            Weapon::Normal => b"NORMAL",
            Weapon::Rapid => b"RAPID",
            Weapon::Spread => b"SPREAD",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Slow, one hit.
    Grunt,
    /// Fast and small, one hit.
    Runner,
    /// Slow and large, three hits.
    Tank,
}

impl Kind {
    #[must_use]
    pub fn size(self) -> i32 {
        match self {
            Kind::Grunt => 8,
            Kind::Runner => 6,
            Kind::Tank => 10,
        }
    }

    /// Speed in sub-pixels per frame at wave 1.
    fn speed(self) -> i32 {
        match self {
            Kind::Grunt => 12,
            Kind::Runner => 24,
            Kind::Tank => 8,
        }
    }

    fn hp(self) -> u8 {
        match self {
            Kind::Tank => 3,
            _ => 1,
        }
    }

    fn points(self) -> u32 {
        match self {
            Kind::Grunt => 10,
            Kind::Runner => 20,
            Kind::Tank => 50,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Bullet {
    pub x: i32,
    pub y: i32,
    vx: i32,
    vy: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct Enemy {
    pub kind: Kind,
    pub hp: u8,
    pub x: i32,
    pub y: i32,
    vx: i32,
    vy: i32,
}

/// What a frame did, for the log.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Events {
    pub started: bool,
    pub wave_up: bool,
    pub over: bool,
}

pub struct Game {
    pub phase: Phase,
    /// World size in pixels.
    pub w: i32,
    pub h: i32,
    /// Ship's top-left corner, in sub-pixels.
    pub ship_x: i32,
    pub ship_y: i32,
    /// Frames the ship stays safe; it blinks meanwhile.
    pub safe: u16,
    pub bullets: [Option<Bullet>; MAX_BULLETS],
    pub enemies: [Option<Enemy>; MAX_ENEMIES],
    pub weapon: Weapon,
    pub base_hp: u8,
    pub lives: u8,
    pub score: u32,
    pub wave: u32,
    kills: u32,
    cooldown: u8,
    spawn_in: u32,
    pub frame: u32,
    rng: u32,
}

impl Game {
    #[must_use]
    pub fn new(w: i32, h: i32) -> Game {
        Game {
            phase: Phase::Title,
            w,
            h,
            ship_x: (w / 2 - SHIP / 2) * SUB,
            ship_y: (h / 2 + BASE * 2) * SUB,
            safe: 0,
            bullets: [None; MAX_BULLETS],
            enemies: [None; MAX_ENEMIES],
            weapon: Weapon::Normal,
            base_hp: BASE_HP,
            lives: LIVES,
            score: 0,
            wave: 1,
            kills: 0,
            cooldown: 0,
            spawn_in: 0,
            frame: 0,
            rng: 0x2545_F491,
        }
    }

    /// The base's top-left corner in world pixels.
    #[must_use]
    pub fn base_pos(&self) -> (i32, i32) {
        ((self.w - BASE) / 2, (self.h - BASE) / 2)
    }

    pub fn step(&mut self, input: &Input) -> Events {
        self.frame = self.frame.wrapping_add(1);
        let mut ev = Events::default();
        match self.phase {
            Phase::Title | Phase::Over => {
                if input.pressed(START) {
                    self.start();
                    ev.started = true;
                }
            }
            Phase::Paused => {
                if input.pressed(START) {
                    self.phase = Phase::Playing;
                }
            }
            Phase::Playing => {
                if input.pressed(START) {
                    self.phase = Phase::Paused;
                } else {
                    self.play(input, &mut ev);
                }
            }
        }
        ev
    }

    /// A new game. The frame count at the Start press stirs the seed.
    fn start(&mut self) {
        let seed = self.rng ^ self.frame.wrapping_mul(0x85EB_CA6B);
        *self = Game::new(self.w, self.h);
        self.rng = if seed == 0 { 1 } else { seed };
        self.phase = Phase::Playing;
        self.spawn_in = 30;
    }

    fn play(&mut self, input: &Input, ev: &mut Events) {
        if input.pressed(SELECT) {
            self.weapon = self.weapon.next();
        }
        self.fly(input);
        self.fire(input);
        self.move_bullets();
        self.move_enemies();
        self.hit_enemies(ev);
        self.spawn();
        if self.base_hp == 0 || self.lives == 0 {
            self.phase = Phase::Over;
            ev.over = true;
        }
    }

    fn fly(&mut self, input: &Input) {
        let axis = |v: i16| {
            let v = i32::from(v);
            if v.abs() < DEAD_ZONE {
                0
            } else {
                v * SHIP_SPEED / 512
            }
        };
        let max_x = (self.w - SHIP) * SUB;
        let max_y = (self.h - SHIP) * SUB;
        self.ship_x = (self.ship_x + axis(input.now.x)).clamp(0, max_x);
        self.ship_y = (self.ship_y + axis(input.now.y)).clamp(0, max_y);
        self.safe = self.safe.saturating_sub(1);
    }

    fn fire(&mut self, input: &Input) {
        self.cooldown = self.cooldown.saturating_sub(1);
        if self.cooldown > 0 {
            return;
        }
        let mut fired = false;
        for (button, dx, dy) in [(A, 1, 0), (B, 0, 1), (X, 0, -1), (Y, -1, 0)] {
            if !input.held(button) {
                continue;
            }
            fired = true;
            let (vx, vy) = (dx * BULLET_SPEED, dy * BULLET_SPEED);
            self.shoot(vx, vy);
            if self.weapon == Weapon::Spread {
                // The side shots lean across the firing direction.
                let (sx, sy) = (dy * SPREAD_SIDE, dx * SPREAD_SIDE);
                self.shoot(vx + sx, vy + sy);
                self.shoot(vx - sx, vy - sy);
            }
        }
        if fired {
            self.cooldown = self.weapon.cooldown();
        }
    }

    fn shoot(&mut self, vx: i32, vy: i32) {
        let x = self.ship_x + (SHIP - BULLET) * SUB / 2;
        let y = self.ship_y + (SHIP - BULLET) * SUB / 2;
        if let Some(slot) = self.bullets.iter_mut().find(|b| b.is_none()) {
            *slot = Some(Bullet { x, y, vx, vy });
        }
    }

    fn move_bullets(&mut self) {
        let (w, h) = (self.w * SUB, self.h * SUB);
        for slot in &mut self.bullets {
            if let Some(b) = slot {
                b.x += b.vx;
                b.y += b.vy;
                if b.x < -BULLET * SUB || b.y < -BULLET * SUB || b.x >= w || b.y >= h {
                    *slot = None;
                }
            }
        }
    }

    /// Moves the enemies; one that reaches the base or the ship damages it
    /// and is gone.
    fn move_enemies(&mut self) {
        let (bx, by) = self.base_pos();
        let base = (bx * SUB, by * SUB, BASE * SUB);
        let ship = (self.ship_x, self.ship_y, SHIP * SUB);
        for slot in &mut self.enemies {
            let Some(e) = slot else { continue };
            e.x += e.vx;
            e.y += e.vy;
            let me = (e.x, e.y, e.kind.size() * SUB);
            if overlap(me, base) {
                self.base_hp = self.base_hp.saturating_sub(1);
                *slot = None;
            } else if self.safe == 0 && overlap(me, ship) {
                self.lives = self.lives.saturating_sub(1);
                self.safe = SAFE_FRAMES;
                *slot = None;
            }
        }
    }

    fn hit_enemies(&mut self, ev: &mut Events) {
        for b in &mut self.bullets {
            let Some(shot) = b else { continue };
            let me = (shot.x, shot.y, BULLET * SUB);
            for slot in &mut self.enemies {
                let Some(e) = slot else { continue };
                if !overlap(me, (e.x, e.y, e.kind.size() * SUB)) {
                    continue;
                }
                *b = None;
                e.hp -= 1;
                if e.hp == 0 {
                    self.score += e.kind.points() * self.wave;
                    self.kills += 1;
                    *slot = None;
                    if self.kills % KILLS_PER_WAVE == 0 {
                        self.wave += 1;
                        ev.wave_up = true;
                    }
                }
                break;
            }
        }
    }

    /// Frames between enemies: 60 at wave 1, down to 15.
    fn spawn_period(&self) -> u32 {
        60u32.saturating_sub(5 * (self.wave - 1)).max(15)
    }

    fn spawn(&mut self) {
        if self.spawn_in > 0 {
            self.spawn_in -= 1;
            return;
        }
        self.spawn_in = self.spawn_period();
        let Some(i) = self.enemies.iter().position(Option::is_none) else {
            return;
        };
        let roll = self.random(100);
        let kind = if self.wave >= 3 && roll < 15 {
            Kind::Tank
        } else if self.wave >= 2 && roll < 45 {
            Kind::Runner
        } else {
            Kind::Grunt
        };
        let size = kind.size();
        // A point on one of the four edges, just inside the field.
        let side = self.random(4);
        let along_x = self.random((self.w - size) as u32) as i32;
        let along_y = self.random((self.h - size) as u32) as i32;
        let (x, y) = match side {
            0 => (along_x, 0),
            1 => (self.w - size, along_y),
            2 => (along_x, self.h - size),
            _ => (0, along_y),
        };
        // Straight at the base's center.
        let (bx, by) = self.base_pos();
        let dx = (bx + BASE / 2) - (x + size / 2);
        let dy = (by + BASE / 2) - (y + size / 2);
        let len = isqrt((dx * dx + dy * dy) as u32).max(1) as i32;
        let speed = kind.speed() + self.wave as i32 - 1;
        self.enemies[i] = Some(Enemy {
            kind,
            hp: kind.hp(),
            x: x * SUB,
            y: y * SUB,
            vx: dx * speed / len,
            vy: dy * speed / len,
        });
    }

    /// xorshift32, reduced to `0..n` (`n` > 0).
    fn random(&mut self, n: u32) -> u32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x % n.max(1)
    }
}

/// Whether two squares (x, y, side) overlap.
fn overlap(a: (i32, i32, i32), b: (i32, i32, i32)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.2 && b.1 < a.1 + a.2
}

/// Integer square root.
fn isqrt(v: u32) -> u32 {
    let mut r = 0u32;
    let mut bit = 1u32 << 30;
    let mut v = v;
    while bit > v {
        bit >>= 2;
    }
    while bit != 0 {
        if v >= r + bit {
            v -= r + bit;
            r = (r >> 1) + bit;
        } else {
            r >>= 1;
        }
        bit >>= 2;
    }
    r
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::gamepad::State;
    use std::vec::Vec;

    fn input(buttons: u8, x: i16, y: i16) -> Input {
        Input {
            now: State { buttons, x, y },
            prev: State::default(),
        }
    }

    fn started() -> Game {
        let mut g = Game::new(240, 400);
        g.step(&input(START, 0, 0));
        g
    }

    fn bullets(g: &Game) -> impl Iterator<Item = &Bullet> {
        g.bullets.iter().flatten()
    }

    #[test]
    fn isqrt_is_exact_on_squares_and_floors_between() {
        for r in [0u32, 1, 7, 100, 465] {
            assert_eq!(isqrt(r * r), r);
            assert_eq!(isqrt(r * r + 2 * r), r);
        }
    }

    #[test]
    fn each_face_button_fires_toward_its_side() {
        for (b, vx, vy) in [(A, 1, 0), (B, 0, 1), (X, 0, -1), (Y, -1, 0)] {
            let mut g = started();
            g.step(&input(b, 0, 0));
            let shots: Vec<_> = bullets(&g).collect();
            assert_eq!(shots.len(), 1);
            assert_eq!(
                (shots[0].vx.signum(), shots[0].vy.signum()),
                (vx, vy),
                "button {b}"
            );
        }
    }

    #[test]
    fn spread_fires_three_and_cooldown_holds_fire() {
        let mut g = started();
        g.step(&input(SELECT, 0, 0));
        g.step(&input(0, 0, 0));
        g.step(&input(SELECT, 0, 0));
        assert_eq!(g.weapon, Weapon::Spread);
        g.step(&input(A, 0, 0));
        assert_eq!(bullets(&g).count(), 3);
        g.step(&input(A, 0, 0));
        assert_eq!(bullets(&g).count(), 3, "still cooling down");
    }

    #[test]
    fn the_stick_moves_the_ship_and_the_field_holds_it() {
        let mut g = started();
        let x0 = g.ship_x;
        g.step(&input(0, 511, 0));
        assert!(g.ship_x > x0);
        g.step(&input(0, 40, 0));
        let x1 = g.ship_x;
        g.step(&input(0, 40, 0));
        assert_eq!(g.ship_x, x1, "inside the dead zone");
        for _ in 0..400 {
            g.step(&input(0, -512, -512));
        }
        assert_eq!((g.ship_x, g.ship_y), (0, 0));
    }

    #[test]
    fn a_shot_kills_a_grunt_and_scores() {
        let mut g = started();
        let (sx, sy) = (g.ship_x, g.ship_y);
        g.enemies[0] = Some(Enemy {
            kind: Kind::Grunt,
            hp: 1,
            x: sx + 20 * SUB,
            y: sy,
            vx: 0,
            vy: 0,
        });
        for _ in 0..6 {
            g.step(&input(A, 0, 0));
        }
        assert!(g.enemies[0].is_none());
        assert_eq!(g.score, 10);
    }

    #[test]
    fn enemies_head_for_the_base_and_hurt_it() {
        let mut g = started();
        // Keep the ship out of it: a hit on the ship could end the game first.
        g.safe = u16::MAX;
        let mut hits = 0;
        for _ in 0..3000 {
            let hp = g.base_hp;
            g.step(&input(0, 0, 0));
            if g.base_hp < hp {
                hits += 1;
            }
            if g.phase == Phase::Over {
                break;
            }
        }
        assert!(hits > 0);
        assert_eq!(g.phase, Phase::Over);
        assert_eq!(g.base_hp, 0);
    }

    #[test]
    fn a_hit_on_the_ship_costs_a_life_then_protects_it() {
        let mut g = started();
        for slot in 0..2 {
            g.enemies[slot] = Some(Enemy {
                kind: Kind::Grunt,
                hp: 1,
                x: g.ship_x,
                y: g.ship_y,
                vx: 0,
                vy: 0,
            });
        }
        g.step(&input(0, 0, 0));
        assert_eq!(g.lives, LIVES - 1);
        assert!(g.safe > 0);
        assert!(g.enemies[1].is_some(), "the second one did not hit");
    }

    #[test]
    fn waves_come_every_fifteen_kills() {
        let mut g = started();
        g.kills = KILLS_PER_WAVE - 1;
        g.enemies[0] = Some(Enemy {
            kind: Kind::Grunt,
            hp: 1,
            x: g.ship_x + 20 * SUB,
            y: g.ship_y,
            vx: 0,
            vy: 0,
        });
        let mut up = false;
        for _ in 0..6 {
            up |= g.step(&input(A, 0, 0)).wave_up;
        }
        assert!(up);
        assert_eq!(g.wave, 2);
    }
}
