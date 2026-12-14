//! Pentafall's rules, with no drawing and no I/O, so they are unit-tested
//! on the host.
//!
//! - Pieces are the 18 one-sided pentominoes (the 12 free ones and the
//!   mirror images of the six that are not symmetric).
//! - The well is `COLS` wide and wraps around: a piece that leaves one side
//!   comes in on the other, and a row is full when it is full all the way
//!   round.
//! - Time is counted in frames: `step` is one frame. The same inputs give
//!   the same game, so a host replay is repeatable.

use crate::gamepad::{A, B, Input, SELECT, START, X, Y};

pub const COLS: usize = 12;
pub const ROWS: usize = 20;
/// Pieces of the preview at most.
pub const NEXT_MAX: usize = 3;

/// A cell: 0 is empty, otherwise the shape's color index (`1..=COLORS`).
pub type Cell = u8;
/// Distinct piece colors. A shape and its mirror image share a color.
pub const COLORS: u8 = 12;

/// Each shape in a 5x5 box as (x, y), rotated about the box's center (2, 2).
const SHAPES: [[(i8, i8); 5]; 18] = [
    [(0, 2), (1, 2), (2, 2), (3, 2), (4, 2)], // I
    [(2, 1), (1, 2), (2, 2), (3, 2), (2, 3)], // X
    [(1, 1), (2, 1), (3, 1), (2, 2), (2, 3)], // T
    [(1, 1), (3, 1), (1, 2), (2, 2), (3, 2)], // U
    [(1, 1), (1, 2), (1, 3), (2, 3), (3, 3)], // V
    [(1, 1), (1, 2), (2, 2), (2, 3), (3, 3)], // W
    [(1, 1), (2, 1), (2, 2), (2, 3), (3, 3)], // Z
    [(3, 1), (2, 1), (2, 2), (2, 3), (1, 3)], // Z mirrored
    [(2, 1), (3, 1), (1, 2), (2, 2), (2, 3)], // F
    [(1, 1), (2, 1), (2, 2), (3, 2), (2, 3)], // F mirrored
    [(2, 0), (2, 1), (2, 2), (2, 3), (3, 3)], // L
    [(2, 0), (2, 1), (2, 2), (2, 3), (1, 3)], // L mirrored
    [(2, 1), (3, 1), (2, 2), (3, 2), (2, 3)], // P
    [(1, 1), (2, 1), (1, 2), (2, 2), (2, 3)], // P mirrored
    [(2, 0), (2, 1), (2, 2), (1, 2), (1, 3)], // N
    [(1, 0), (1, 1), (1, 2), (2, 2), (2, 3)], // N mirrored
    [(2, 0), (2, 1), (2, 2), (2, 3), (3, 1)], // Y
    [(2, 0), (2, 1), (2, 2), (2, 3), (1, 1)], // Y mirrored
];
pub const SHAPE_COUNT: u8 = SHAPES.len() as u8;

/// The color of shape `k`: mirror images share their shape's color.
#[must_use]
pub fn color_of(k: u8) -> Cell {
    let k = k as usize;
    let c = if k < 6 { k } else { 6 + (k - 6) / 2 };
    c as Cell + 1
}

/// The cells of shape `k` after `rot` quarter turns clockwise, in its box.
#[must_use]
pub fn cells(k: u8, rot: u8) -> [(i8, i8); 5] {
    let mut out = SHAPES[k as usize];
    for _ in 0..rot % 4 {
        for c in &mut out {
            *c = (4 - c.1, c.0);
        }
    }
    out
}

/// Points for 0..=5 rows cleared at once, times the level.
const LINE_POINTS: [u32; 6] = [0, 100, 300, 600, 1000, 1500];
const LINES_PER_LEVEL: u32 = 10;
/// Stick deflection that counts as a push.
const DEAD_ZONE: i16 = 160;
/// Deflection of a full push: faster auto-repeat.
const FULL_PUSH: i16 = 400;
/// Frames a push is held before it repeats, and the repeat period at a
/// partial and at a full push.
const REPEAT_DELAY: u8 = 8;
const REPEAT_SLOW: u8 = 4;
const REPEAT_FAST: u8 = 1;
/// Horizontal offsets tried when a rotation does not fit, then one row up.
const KICKS: [(i8, i8); 6] = [(0, 0), (1, 0), (-1, 0), (2, 0), (-2, 0), (0, -1)];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Title,
    Playing,
    Paused,
    Over,
}

/// The falling piece. `x` wraps; `y` may be negative above the well.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Piece {
    pub kind: u8,
    pub rot: u8,
    pub x: i8,
    pub y: i8,
}

impl Piece {
    fn spawn(kind: u8) -> Piece {
        let top = SHAPES[kind as usize].iter().map(|c| c.1).min().unwrap_or(0);
        Piece {
            kind,
            rot: 0,
            x: (COLS / 2) as i8 - 2,
            y: -top,
        }
    }

    /// Cells in the well as (column, row); the column already wrapped.
    #[must_use]
    pub fn cells(&self) -> [(usize, i8); 5] {
        cells(self.kind, self.rot).map(|(cx, cy)| {
            let col = (i16::from(self.x) + i16::from(cx)).rem_euclid(COLS as i16) as usize;
            (col, self.y + cy)
        })
    }
}

/// What a frame did, for the log.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Events {
    pub started: bool,
    pub locked: bool,
    /// Rows cleared by the piece that locked this frame.
    pub cleared: u8,
    pub over: bool,
}

pub struct Game {
    pub phase: Phase,
    pub well: [[Cell; COLS]; ROWS],
    pub piece: Piece,
    pub hold: Option<u8>,
    hold_used: bool,
    pub next: [u8; NEXT_MAX],
    /// Pieces of the preview shown: 1 or `NEXT_MAX` (Select).
    pub next_shown: usize,
    pub score: u32,
    pub lines: u32,
    rng: u32,
    frame: u32,
    /// Frames until gravity moves the piece.
    fall: u32,
    /// Horizontal push held: direction and frames held.
    push_dir: i8,
    push_frames: u8,
    /// Whether a down push drops faster. Off after a lock until the stick
    /// comes back, so a held push does not carry on into the next piece.
    soft_armed: bool,
}

impl Game {
    #[must_use]
    pub fn new() -> Game {
        Game {
            phase: Phase::Title,
            well: [[0; COLS]; ROWS],
            piece: Piece::spawn(0),
            hold: None,
            hold_used: false,
            next: [0; NEXT_MAX],
            next_shown: NEXT_MAX,
            score: 0,
            lines: 0,
            rng: 0x9E37_79B9,
            frame: 0,
            fall: 0,
            push_dir: 0,
            push_frames: 0,
            soft_armed: true,
        }
    }

    #[must_use]
    pub fn level(&self) -> u32 {
        1 + self.lines / LINES_PER_LEVEL
    }

    /// Frames per row of gravity: 32 at level 1, down to 2.
    fn gravity(&self) -> u32 {
        32u32.saturating_sub(3 * (self.level() - 1)).max(2)
    }

    /// One frame.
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

    /// A new game. The frame count at the Start press stirs the seed, so
    /// two games differ on hardware while a replay stays repeatable.
    fn start(&mut self) {
        let seed = self.rng ^ self.frame.wrapping_mul(0x85EB_CA6B);
        *self = Game::new();
        self.rng = if seed == 0 { 1 } else { seed };
        self.phase = Phase::Playing;
        let first = self.draw_kind(SHAPE_COUNT);
        let mut prev = first;
        for i in 0..NEXT_MAX {
            prev = self.draw_kind(prev);
            self.next[i] = prev;
        }
        self.piece = Piece::spawn(first);
        self.fall = self.gravity();
    }

    fn play(&mut self, input: &Input, ev: &mut Events) {
        if input.pressed(SELECT) {
            self.next_shown = if self.next_shown == 1 { NEXT_MAX } else { 1 };
        }
        if input.pressed(Y) && !self.hold_used {
            self.swap_hold(ev);
            if ev.over {
                return;
            }
        }
        if input.pressed(A) {
            self.rotate(1);
        }
        if input.pressed(B) {
            self.rotate(3);
        }
        self.shift(input.now.x);
        if input.pressed(X) {
            let mut rows = 0;
            while self.try_move(0, 1) {
                rows += 1;
            }
            self.score += 2 * rows;
            self.lock(ev);
            return;
        }
        let down = input.now.y > DEAD_ZONE;
        if !down {
            self.soft_armed = true;
        }
        let soft = down && self.soft_armed;
        self.fall = self.fall.saturating_sub(1);
        if soft || self.fall == 0 {
            self.fall = self.gravity();
            if self.try_move(0, 1) {
                if soft {
                    self.score += 1;
                }
            } else {
                self.lock(ev);
            }
        }
    }

    /// Horizontal movement from the stick: one column at the push, then
    /// auto-repeat after `REPEAT_DELAY`, faster at a full push.
    fn shift(&mut self, x: i16) {
        let dir = if x > DEAD_ZONE {
            1
        } else if x < -DEAD_ZONE {
            -1
        } else {
            0
        };
        if dir != self.push_dir {
            self.push_dir = dir;
            self.push_frames = 0;
            if dir != 0 {
                self.try_move(dir, 0);
            }
            return;
        }
        if dir == 0 {
            return;
        }
        self.push_frames = self.push_frames.saturating_add(1);
        if self.push_frames >= REPEAT_DELAY {
            let period = if x.abs() >= FULL_PUSH {
                REPEAT_FAST
            } else {
                REPEAT_SLOW
            };
            if (self.push_frames - REPEAT_DELAY) % period == 0 {
                self.try_move(dir, 0);
            }
        }
    }

    fn rotate(&mut self, quarter: u8) {
        let turned = Piece {
            rot: (self.piece.rot + quarter) % 4,
            ..self.piece
        };
        for (dx, dy) in KICKS {
            let p = Piece {
                x: turned.x + dx,
                y: turned.y + dy,
                ..turned
            };
            if self.fits(&p) {
                self.piece = p;
                return;
            }
        }
    }

    fn try_move(&mut self, dx: i8, dy: i8) -> bool {
        let p = Piece {
            x: (self.piece.x + dx).rem_euclid(COLS as i8),
            y: self.piece.y + dy,
            ..self.piece
        };
        if self.fits(&p) {
            self.piece = p;
            true
        } else {
            false
        }
    }

    /// Whether `p` is inside the well (above the top is allowed) and on no
    /// filled cell.
    #[must_use]
    pub fn fits(&self, p: &Piece) -> bool {
        p.cells()
            .iter()
            .all(|&(col, row)| row < ROWS as i8 && (row < 0 || self.well[row as usize][col] == 0))
    }

    fn swap_hold(&mut self, ev: &mut Events) {
        let current = self.piece.kind;
        let incoming = match self.hold {
            Some(k) => k,
            None => self.take_next(),
        };
        self.hold = Some(current);
        self.hold_used = true;
        self.spawn(incoming, ev);
    }

    fn lock(&mut self, ev: &mut Events) {
        let color = color_of(self.piece.kind);
        let mut above = false;
        for (col, row) in self.piece.cells() {
            if row < 0 {
                above = true;
            } else {
                self.well[row as usize][col] = color;
            }
        }
        ev.locked = true;
        self.soft_armed = false;
        let n = self.clear_rows();
        ev.cleared = n;
        self.lines += u32::from(n);
        self.score += LINE_POINTS[n as usize] * self.level();
        if above {
            self.phase = Phase::Over;
            ev.over = true;
            return;
        }
        self.hold_used = false;
        let k = self.take_next();
        self.spawn(k, ev);
    }

    fn spawn(&mut self, kind: u8, ev: &mut Events) {
        self.piece = Piece::spawn(kind);
        self.fall = self.gravity();
        if !self.fits(&self.piece) {
            self.phase = Phase::Over;
            ev.over = true;
        }
    }

    /// Removes full rows, moves the rest down, and returns how many.
    fn clear_rows(&mut self) -> u8 {
        let mut n = 0;
        let mut dst = ROWS;
        for src in (0..ROWS).rev() {
            if self.well[src].iter().all(|&c| c != 0) {
                n += 1;
                continue;
            }
            dst -= 1;
            self.well[dst] = self.well[src];
        }
        for row in &mut self.well[..dst] {
            *row = [0; COLS];
        }
        n
    }

    fn take_next(&mut self) -> u8 {
        let k = self.next[0];
        self.next.copy_within(1.., 0);
        let last = self.next[NEXT_MAX - 2];
        self.next[NEXT_MAX - 1] = self.draw_kind(last);
        k
    }

    /// A random shape, drawn again once if it equals `prev`.
    fn draw_kind(&mut self, prev: u8) -> u8 {
        let mut k = self.random(SHAPE_COUNT);
        if k == prev {
            k = self.random(SHAPE_COUNT);
        }
        k
    }

    /// xorshift32, reduced to `0..n`.
    fn random(&mut self, n: u8) -> u8 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x % u32::from(n)) as u8
    }
}

impl Default for Game {
    fn default() -> Self {
        Game::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamepad::State;

    fn press(b: u8) -> Input {
        Input {
            now: State {
                buttons: b,
                ..State::default()
            },
            prev: State::default(),
        }
    }

    fn idle() -> Input {
        Input::default()
    }

    fn started() -> Game {
        let mut g = Game::new();
        g.step(&press(START));
        g
    }

    #[test]
    fn every_shape_has_five_distinct_cells_in_every_rotation() {
        for k in 0..SHAPE_COUNT {
            for r in 0..4 {
                let c = cells(k, r);
                for i in 0..5 {
                    assert!((0..5).contains(&c[i].0) && (0..5).contains(&c[i].1));
                    for j in 0..i {
                        assert_ne!(c[i], c[j], "shape {k} rot {r}");
                    }
                }
            }
        }
    }

    #[test]
    fn four_turns_give_the_start_back() {
        for k in 0..SHAPE_COUNT {
            assert_eq!(cells(k, 4), cells(k, 0));
        }
    }

    #[test]
    fn colors_pair_mirror_images() {
        assert_eq!(color_of(6), color_of(7));
        assert_eq!(color_of(16), color_of(17));
        assert_ne!(color_of(5), color_of(6));
        assert_eq!(color_of(17), COLORS);
    }

    #[test]
    fn start_begins_play_and_pause_toggles() {
        let mut g = started();
        assert_eq!(g.phase, Phase::Playing);
        g.step(&press(START));
        assert_eq!(g.phase, Phase::Paused);
        g.step(&idle());
        g.step(&press(START));
        assert_eq!(g.phase, Phase::Playing);
    }

    #[test]
    fn the_well_wraps_around() {
        let mut g = started();
        g.piece = Piece {
            kind: 0,
            rot: 0,
            x: 0,
            y: 5,
        };
        // Horizontal I at x 0 covers columns 0..5; one step left wraps.
        assert!(g.try_move(-1, 0));
        let cols = g.piece.cells().map(|c| c.0);
        assert_eq!(cols, [11, 0, 1, 2, 3]);
    }

    #[test]
    fn a_full_row_clears_across_the_seam() {
        let mut g = started();
        // Row 19 full except columns 11, 0, 1, 2, 3: the horizontal I fills
        // them across the seam.
        for c in 4..11 {
            g.well[ROWS - 1][c] = 1;
        }
        g.well[ROWS - 2][5] = 2;
        g.piece = Piece {
            kind: 0,
            rot: 0,
            x: -1,
            y: (ROWS - 1) as i8 - 2,
        };
        let mut ev = Events::default();
        g.lock(&mut ev);
        assert_eq!(ev.cleared, 1);
        assert_eq!(g.lines, 1);
        assert_eq!(g.score, 100);
        assert_eq!(g.well[ROWS - 1][5], 2, "the row above moved down");
        assert!(g.well[ROWS - 2].iter().all(|&c| c == 0));
    }

    #[test]
    fn hard_drop_lands_and_scores_two_per_row() {
        let mut g = started();
        let ev = g.step(&press(X));
        assert!(ev.locked);
        let bottom = g.well[ROWS - 1].iter().filter(|&&c| c != 0).count();
        assert!(bottom > 0, "the piece reached the floor");
        // A piece spawns with its top in row 0 and is at most 5 rows tall.
        assert!(g.score >= 2 * (ROWS as u32 - 5));
    }

    #[test]
    fn rotation_kicks_off_the_stack() {
        let mut g = started();
        // A vertical I next to a wall of cells: turning it flat must kick.
        g.piece = Piece {
            kind: 0,
            rot: 1,
            x: 3,
            y: 8,
        };
        for row in 0..ROWS {
            g.well[row][7] = 1;
        }
        assert!(g.fits(&g.piece));
        g.rotate(1);
        assert_eq!(g.piece.rot, 2);
        assert!(g.fits(&g.piece));
    }

    #[test]
    fn hold_swaps_once_per_piece() {
        let mut g = started();
        let first = g.piece.kind;
        g.step(&press(Y));
        assert_eq!(g.hold, Some(first));
        let second = g.piece.kind;
        g.step(&idle());
        g.step(&press(Y));
        assert_eq!(g.piece.kind, second, "second hold refused");
    }

    #[test]
    fn select_switches_the_preview_length() {
        let mut g = started();
        assert_eq!(g.next_shown, NEXT_MAX);
        g.step(&press(SELECT));
        assert_eq!(g.next_shown, 1);
    }

    #[test]
    fn stacking_to_the_top_ends_the_game() {
        let mut g = started();
        let mut over = false;
        for _ in 0..200 {
            if g.step(&press(X)).over {
                over = true;
                break;
            }
            g.step(&idle());
        }
        assert!(over);
        assert_eq!(g.phase, Phase::Over);
        let ev = g.step(&press(START));
        assert!(ev.started);
        assert_eq!(g.score, 0);
    }

    #[test]
    fn a_held_soft_drop_stops_at_the_next_piece() {
        let mut g = started();
        let down = Input {
            now: State {
                y: 400,
                ..State::default()
            },
            prev: State::default(),
        };
        let mut locked = false;
        for _ in 0..ROWS {
            locked |= g.step(&down).locked;
        }
        assert!(locked);
        let y = g.piece.y;
        g.step(&down);
        g.step(&down);
        assert_eq!(g.piece.y, y, "the new piece waits for the stick to return");
        g.step(&idle());
        g.step(&down);
        assert_eq!(g.piece.y, y + 1);
    }

    #[test]
    fn stick_moves_once_then_repeats() {
        let mut g = started();
        let push = Input {
            now: State {
                x: 300,
                ..State::default()
            },
            prev: State::default(),
        };
        let x0 = g.piece.x;
        g.step(&push);
        assert_eq!(g.piece.x, (x0 + 1).rem_euclid(COLS as i8));
        for _ in 1..REPEAT_DELAY {
            g.step(&push);
        }
        assert_eq!(g.piece.x, (x0 + 1).rem_euclid(COLS as i8), "no repeat yet");
        g.step(&push);
        assert_eq!(g.piece.x, (x0 + 2).rem_euclid(COLS as i8));
    }
}
