//! What moves in the empty parts of the window: a small scene to each look.
//!
//! It is drawn last and only into cells that have nothing on them and nothing right beside
//! them, with room to spare round every word, so it never crowds what is being read. It is
//! drawn in solid blocks, two across and four down to a cell, so a vein is one unbroken
//! line and a fish has fins.

use std::f32::consts::TAU;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use crate::looks::Scene;
use crate::paint;
use crate::theme::Theme;

/// how much shorter a circle is in blocks down than across, so that it looks round
const ROUND: f32 = 0.95;

/// the colour of a block: a pigment round the ring, and how far it is taken toward the
/// paper, or below nought toward white
#[derive(Debug, Clone, Copy, Default)]
struct Ink {
    pigment: f32,
    tone: f32,
}

fn ink(pigment: f32, tone: f32) -> Ink {
    Ink { pigment, tone }
}

struct Canvas {
    cells: (usize, usize),
    /// how many blocks across and down
    w: f32,
    h: f32,
    blocks: Vec<(u8, Ink)>,
    /// single characters that twinkle: column, row, glyph, colour
    stars: Vec<(usize, usize, &'static str, Ink)>,
    /// which cells have room to be drawn in
    free: Vec<bool>,
}

/// an empty stretch of the window, in blocks: somewhere a whole creature can live
#[derive(Debug, Clone, Copy)]
struct Patch {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Canvas {
    fn new(columns: u16, rows: u16) -> Self {
        let cells = (columns as usize, rows as usize);
        Self {
            cells,
            w: f32::from(columns) * 2.0,
            h: f32::from(rows) * 4.0,
            blocks: vec![(0, Ink::default()); cells.0 * cells.1],
            stars: Vec::new(),
            free: vec![true; cells.0 * cells.1],
        }
    }

    /// the biggest empty stretches, each at least this many cells and no two touching
    ///
    /// a shape that moves is kept inside one of these, so it is never cut in half by a word
    fn patches(&self, wide: usize, tall: usize, most: usize) -> Vec<Patch> {
        let (columns, rows) = self.cells;
        let mut free = self.free.clone();
        let mut found = Vec::new();
        while found.len() < most {
            // the largest rectangle under the heights of the empty cells above each row
            let mut heights = vec![0; columns];
            let mut best: Option<(usize, usize, usize, usize, usize)> = None;
            for row in 0..rows {
                for (x, height) in heights.iter_mut().enumerate() {
                    *height = if free[row * columns + x] { *height + 1 } else { 0 };
                }
                for left in 0..columns {
                    let mut low = heights[left];
                    for right in left..columns {
                        low = low.min(heights[right]);
                        // no creature wants more than this, and the rest is room for another
                        let (w, h) = (right - left + 1, low.min(tall * 3));
                        if h < tall || w > wide * 3 {
                            break;
                        }
                        if w >= wide && best.is_none_or(|best| w * h >= best.0) {
                            best = Some((w * h, left, row + 1 - h, w, h));
                        }
                    }
                }
            }
            let Some((_, x, y, w, h)) = best else {
                break;
            };
            for row in y.saturating_sub(1)..(y + h + 1).min(rows) {
                for column in x.saturating_sub(2)..(x + w + 2).min(columns) {
                    free[row * columns + column] = false;
                }
            }
            found.push(Patch { x: x as f32 * 2.0, y: y as f32 * 4.0, w: w as f32 * 2.0, h: h as f32 * 4.0 });
        }
        found
    }

    /// where a block is kept: which cell, and which of its eight
    fn at(&self, x: f32, y: f32) -> Option<(usize, u8)> {
        if x < 0.0 || y < 0.0 || x >= self.w || y >= self.h {
            return None;
        }
        let (x, y) = (x as usize, y as usize);
        Some((y / 4 * self.cells.0 + x / 2, 1 << (y % 4 * 2 + x % 2)))
    }

    fn dot(&mut self, x: f32, y: f32, ink: Ink) {
        if let Some((cell, bit)) = self.at(x, y) {
            self.blocks[cell].0 |= bit;
            self.blocks[cell].1 = ink;
        }
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), ink: Ink) {
        let steps = ((to.0 - from.0).abs().max((to.1 - from.1).abs()) * 1.5).ceil().max(1.0);
        for step in 0..=steps as usize {
            let t = step as f32 / steps;
            self.dot(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t, ink);
        }
    }

    /// a line that goes from one thickness to another
    fn stroke(&mut self, from: (f32, f32), to: (f32, f32), wide: (f32, f32), ink: Ink) {
        let steps = ((to.0 - from.0).abs().max((to.1 - from.1).abs()) * 1.5).ceil().max(1.0);
        for step in 0..=steps as usize {
            let t = step as f32 / steps;
            let (x, y) = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            let r = (wide.0 + (wide.1 - wide.0) * t) / 2.0;
            if r <= 0.6 {
                self.dot(x, y, ink);
            } else {
                self.oval((x, y), r, r * ROUND, ink);
            }
        }
    }

    /// every block inside an ellipse, handed to `each`
    fn inside(centre: (f32, f32), rx: f32, ry: f32, mut each: impl FnMut(f32, f32)) {
        let (rx, ry) = (rx.max(0.5), ry.max(0.5));
        let mut y = (centre.1 - ry).floor() + 0.5;
        while y <= centre.1 + ry {
            let mut x = (centre.0 - rx).floor() + 0.5;
            while x <= centre.0 + rx {
                if ((x - centre.0) / rx).powi(2) + ((y - centre.1) / ry).powi(2) <= 1.0 {
                    each(x, y);
                }
                x += 1.0;
            }
            y += 1.0;
        }
    }

    fn oval(&mut self, centre: (f32, f32), rx: f32, ry: f32, ink: Ink) {
        Self::inside(centre, rx, ry, |x, y| self.dot(x, y, ink));
    }

    /// take back what was drawn inside an ellipse, for one shape lying over another
    fn hollow(&mut self, centre: (f32, f32), rx: f32, ry: f32) {
        Self::inside(centre, rx, ry, |x, y| {
            if let Some((cell, bit)) = self.at(x, y) {
                self.blocks[cell].0 &= !bit;
            }
        });
    }

    /// a fine gap ruled through a shape, which is what draws a scale or the rib of a leaf
    fn cut(&mut self, from: (f32, f32), to: (f32, f32)) {
        let steps = ((to.0 - from.0).abs().max((to.1 - from.1).abs()) * 1.5).ceil().max(1.0);
        for step in 0..=steps as usize {
            let t = step as f32 / steps;
            if let Some((cell, bit)) = self.at(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t) {
                self.blocks[cell].0 &= !bit;
            }
        }
    }

    fn triangle(&mut self, a: (f32, f32), b: (f32, f32), c: (f32, f32), ink: Ink) {
        let side = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
        let mut y = a.1.min(b.1).min(c.1).floor() + 0.5;
        while y <= a.1.max(b.1).max(c.1) {
            let mut x = a.0.min(b.0).min(c.0).floor() + 0.5;
            while x <= a.0.max(b.0).max(c.0) {
                let (one, two, three) = (side(a, b, (x, y)), side(b, c, (x, y)), side(c, a, (x, y)));
                if (one >= 0.0 && two >= 0.0 && three >= 0.0) || (one <= 0.0 && two <= 0.0 && three <= 0.0) {
                    self.dot(x, y, ink);
                }
                x += 1.0;
            }
            y += 1.0;
        }
    }

    /// part of an oval ring, from one turn to another, a turn being one
    fn arc(&mut self, centre: (f32, f32), rx: f32, from: f32, to: f32, ink: Ink) {
        let steps = (rx * TAU * (to - from).abs() * 1.5).ceil().max(1.0);
        for step in 0..=steps as usize {
            let angle = (from + (to - from) * step as f32 / steps) * TAU;
            self.dot(centre.0 + angle.cos() * rx, centre.1 + angle.sin() * rx * ROUND, ink);
        }
    }

    /// a character at a block's cell
    fn star(&mut self, x: f32, y: f32, glyph: &'static str, ink: Ink) {
        if x >= 0.0 && y >= 0.0 && x < self.w && y < self.h {
            self.stars.push((x as usize / 2, y as usize / 4, glyph, ink));
        }
    }
}

/// a number between nought and one that is always the same for the same two
fn chance(a: usize, b: usize) -> f32 {
    let mut x = (a as u32).wrapping_mul(0x9e37_79b9) ^ (b as u32).wrapping_mul(0x85eb_ca6b);
    x = (x ^ (x >> 16)).wrapping_mul(0x45d9_f3b5);
    x = (x ^ (x >> 16)).wrapping_mul(0x45d9_f3b5);
    ((x ^ (x >> 16)) % 10_000) as f32 / 10_000.0
}

/// how many of a thing a window this wide has room for
fn count(w: f32, apart: f32) -> usize {
    (w / apart).ceil() as usize
}

/// stars that come and go, one about every `apart` blocks across, down to `deep`
fn twinkle(c: &mut Canvas, t: f32, apart: f32, deep: f32, pigment: f32, tone: f32) {
    for star in 0..count(c.w, apart) {
        let life = (t * (0.7 + chance(star, 21)) + chance(star, 22) * TAU).sin();
        if life < -0.2 {
            continue;
        }
        let glyph = if life > 0.85 {
            "\u{2726}"
        } else if life > 0.45 {
            "\u{2727}"
        } else {
            "\u{00b7}"
        };
        let (x, y) = (chance(star, 23) * c.w, chance(star, 24) * c.h * deep);
        c.star(x, y, glyph, ink(pigment + chance(star, 25) * 0.2, tone));
    }
}

/// a flower of five round petals in one colour, with the paper showing at its heart
fn blossom(c: &mut Canvas, at: (f32, f32), r: f32, turn: f32, petals: Ink) {
    for petal in 0..5 {
        let a = petal as f32 / 5.0 * TAU + turn;
        c.oval((at.0 + a.cos() * r, at.1 + a.sin() * r * ROUND), r * 0.6, r * 0.6 * ROUND, petals);
    }
    c.oval(at, r * 0.75, r * 0.75 * ROUND, petals);
    c.hollow(at, r * 0.28, r * 0.28 * ROUND);
}

/// a vein of gold wandering across the stone, swelling and thinning, forking into hairs,
/// with a light that runs along it
fn vein(c: &mut Canvas, t: f32, which: usize) {
    let w = c.w;
    let base = c.h * (0.12 + 0.46 * which as f32);
    let fall = c.h * (0.16 + 0.1 * chance(which, 32));
    let phase = chance(which, 31) * TAU;
    let at = |x: f32| {
        base + fall * (x / w) + (x * 0.045 + phase).sin() * 5.0 + (x * 0.13 + phase * 2.0).sin() * 1.8 + (x * 0.37).sin() * 0.7
    };
    let glint = (t * 30.0 + which as f32 * 110.0) % (w + 120.0) - 30.0;
    let mut x = 0.0;
    let mut step = 0;
    while x < w {
        let next = x + 1.5;
        let lit = (1.0 - (x - glint).abs() / 16.0).max(0.0);
        let swell = 1.0 + ((x * 0.031 + phase).sin() + 1.0) * 0.6 + lit * 0.9;
        let gold = if lit > 0.45 { ink(0.4, -0.15) } else { ink(0.2, 0.0) };
        c.stroke((x, at(x)), (next, at(next)), (swell, swell), gold);
        // a second, paler thread that leaves the vein and comes back to it
        let part = |x: f32| at(x) + (x * 0.028 + phase).sin().max(0.0) * 7.0;
        if part(x) - at(x) > 1.0 {
            c.line((x, part(x)), (next, part(next)), ink(0.0, 0.35));
        }
        // hairs that fork off and fork again
        if chance(which + 40, step) > 0.9 {
            let way = if chance(which + 41, step) > 0.5 { 1.0 } else { -1.0 };
            let elbow = (x + 6.0, at(x) + way * 4.0);
            let end = (elbow.0 + 8.0, elbow.1 + way * (2.0 + 5.0 * chance(which + 42, step)));
            c.stroke((x, at(x)), elbow, (1.5, 1.0), ink(0.0, 0.1));
            c.line(elbow, end, ink(0.0, 0.25));
            c.line(elbow, (elbow.0 + 7.0, elbow.1 + way * 0.5), ink(0.0, 0.45));
        }
        if lit > 0.9 && step % 4 == 0 {
            c.star(x + 3.0, at(x) - 5.0, "\u{2726}", ink(0.0, 0.0));
        }
        x = next;
        step += 1;
    }
}

/// one koi seen from the side, swimming to and fro across its patch of water: a deep body
/// with a round head, a forked tail that beats, two fins, an eye and the line of the gill
fn koi(c: &mut Canvas, t: f32, fish: usize, water: Patch) {
    let colour = match fish % 3 {
        0 => ink(0.4, 0.0),
        1 => ink(0.8, -0.6),
        _ => ink(0.8, 0.0),
    };
    let fin = ink(colour.pigment, colour.tone + 0.35);
    // there and back again, facing the way it is going
    let travel = (water.w - 30.0).max(0.0);
    let turn = (t * 6.0 / travel.max(12.0) + chance(fish, 9) * 2.0).rem_euclid(2.0);
    let way = if turn < 1.0 { 1.0 } else { -1.0 };
    let along = if turn < 1.0 { turn } else { 2.0 - turn };
    let x = water.x + water.w / 2.0 + (along - 0.5) * travel;
    let y = water.y + water.h / 2.0 + (t * 1.1 + fish as f32 * 2.0).sin() * (water.h / 2.0 - 7.0).clamp(0.0, 3.0);
    // a point so far ahead of the middle, and so far below it
    let at = |ahead: f32, down: f32| (x + way * ahead, y + down);
    let beat = (t * 6.0 + fish as f32).sin();
    c.triangle(at(3.0, -4.0), at(-6.0, -7.0), at(-5.0, -3.0), fin);
    c.triangle(at(2.0, 4.0), at(-3.0, 7.0), at(-3.0, 3.0), fin);
    for lobe in [-1.0, 1.0] {
        c.triangle(at(-8.0, 0.0), at(-14.0 + beat.abs(), lobe * 5.5 + beat), at(-11.0, lobe * 0.5), colour);
    }
    // the body: round at the head, drawn in to the root of the tail
    c.oval(at(3.0, 0.0), 8.0, 4.6, colour);
    c.triangle(at(2.0, -4.5), at(-10.0, 0.0), at(2.0, 4.5), colour);
    let eye = at(7.5, -1.5);
    c.hollow(eye, 1.0, 1.0);
    for step in -3..=3 {
        let down = step as f32;
        let gill = at(4.0 + down * down * 0.18, down);
        c.cut(gill, gill);
    }
}

/// a lily leaf lying on the water, a wedge out of it, and a lotus standing clear above
fn lily(c: &mut Canvas, t: f32, n: usize, water: Patch) {
    let x = water.x + water.w / 2.0 + (t * 0.3 + n as f32).sin() * 2.0;
    let y = water.y + water.h - 5.0;
    let ring = (t * 0.25 + chance(n, 5)) % 1.0;
    let wide = 12.0 + ring * (water.w / 2.0 - 13.0).max(0.0);
    for side in [0.0, 0.5] {
        // a ripple seen at a slant is much flatter than it is wide
        let steps = (wide * 4.0) as usize;
        for step in 0..=steps {
            let a = (side + 0.06 + 0.38 * step as f32 / steps as f32) * TAU;
            c.dot(x + a.cos() * wide, y + a.sin() * 4.0, ink(0.6, 0.35 + ring * 0.5));
        }
    }
    c.oval((x, y), 9.0, 3.2, ink(0.0, 0.2));
    c.hollow((x, y), 0.5, 0.5);
    c.triangle((x, y), (x + 11.0, y - 2.5), (x + 11.0, y + 1.0), ink(0.0, 0.2));
    for step in 0..=20 {
        let s = step as f32 / 20.0;
        c.cut((x, y), (x + 11.0, y - 2.5 + s * 3.5));
    }
    if water.h >= 20.0 {
        let petals = ink(0.8, -0.35);
        let foot = y - 5.0;
        for (lean, tall) in [(-5.0, 4.0), (0.0, 7.0), (5.0, 4.0)] {
            c.triangle((x - 2.5 + lean * 0.3, foot), (x + lean, foot - tall), (x + 2.5 + lean * 0.3, foot), petals);
        }
    }
}

fn scene(c: &mut Canvas, which: Scene, t: f32) {
    let (w, h) = (c.w, c.h);
    match which {
        Scene::Garden => {
            // flowers stand along the foot of every empty stretch, butterflies over them
            for (n, bed) in c.patches(8, 4, 8).into_iter().enumerate() {
                for i in 0..count(bed.w - 10.0, 17.0) {
                    let seed = n * 16 + i;
                    let x = bed.x + 5.0 + i as f32 * 17.0 + chance(seed, 1) * 4.0;
                    let foot = bed.y + bed.h - 1.0;
                    let tall = (7.0 + chance(seed, 2) * 9.0).min(bed.h - 6.0);
                    let sway = (t * 1.2 + seed as f32).sin() * 1.2;
                    let head = (x + sway, foot - tall);
                    let petals = ink(chance(seed, 3), 0.0);
                    c.line((x, foot), head, ink(0.4, 0.2));
                    let side = if seed % 2 == 0 { 1.0 } else { -1.0 };
                    let leaf = (x + side * 2.5 + sway * 0.4, foot - tall * 0.4);
                    c.triangle((x, leaf.1 + 2.0), (leaf.0 + side * 2.0, leaf.1 - 2.0), (leaf.0, leaf.1 + 1.5), ink(0.4, 0.2));
                    if seed % 3 == 1 {
                        // a tulip, with the two notches in its cup
                        c.oval(head, 3.0, 3.4, petals);
                        for notch in [-1.3, 1.3] {
                            c.hollow((head.0 + notch, head.1 - 3.2), 0.9, 2.2);
                        }
                    } else {
                        blossom(c, head, 2.6, t * 0.3 + seed as f32, petals);
                    }
                }
                if n < 3 && bed.h >= 24.0 {
                    let x = bed.x + bed.w / 2.0 + (t * 0.7 + n as f32 * 2.0).sin() * (bed.w / 2.0 - 8.0).max(0.0);
                    let y = bed.y + 7.0 + (t * 1.7 + n as f32).sin() * 2.5;
                    let open = 2.0 + (t * 8.0 + n as f32).sin().abs() * 4.0;
                    let wing = ink(chance(n, 64), 0.0);
                    for side in [-1.0, 1.0] {
                        c.oval((x + side * (open * 0.5 + 0.5), y - 1.5), open * 0.55, 2.6, wing);
                        c.oval((x + side * (open * 0.4 + 0.5), y + 2.0), open * 0.4, 1.7, wing);
                    }
                    c.line((x, y - 2.5), (x, y + 3.0), wing);
                }
            }
        }
        Scene::Petals => {
            let sway = (t * 0.8).sin() * 1.0;
            let air = c.patches(10, 5, 7);
            let top = |p: &Patch| p.x + p.w - p.y * 2.0;
            let home = (0..air.len()).filter(|n| air[*n].w >= 36.0).max_by(|a, b| top(&air[*a]).total_cmp(&top(&air[*b])));
            for (n, air) in air.iter().enumerate() {
                if Some(n) == home {
                    // a bough reaching across the top of it, in flower
                    let wood = ink(0.6, 0.15);
                    let reach = (air.w - 6.0).min(70.0);
                    let mut from = (air.x + air.w, air.y + 2.0);
                    for i in 1..6 {
                        let p = i as f32 / 5.0;
                        let next = (air.x + air.w - reach * p, air.y + 2.0 + p * 4.0 + chance(i, 7) * 3.0 + sway * p);
                        c.stroke(from, next, (3.2 - p * 1.8, 2.8 - p * 1.8), wood);
                        let hang = (next.0, (next.1 + 6.0 + chance(i, 9) * 4.0).min(air.y + air.h - 5.0));
                        c.line(next, hang, wood);
                        blossom(c, hang, 3.4, i as f32 + sway * 0.1, ink(chance(i, 8) * 0.4, 0.0));
                        from = next;
                    }
                    continue;
                }
                for i in 0..count(air.w, 40.0) {
                    let seed = n * 16 + i;
                    let room = (air.h - 11.0).max(1.0);
                    let fall = (t * (2.0 + chance(seed, 11) * 2.0) + chance(seed, 12) * room) % room;
                    let x = air.x + 7.0 + chance(seed, 13) * (air.w - 14.0).max(0.0) + (t + seed as f32).sin() * 2.0;
                    blossom(c, (x, air.y + 5.5 + fall), 3.0, t * 0.9 + seed as f32, ink(chance(seed, 14) * 0.4, 0.1));
                }
            }
        }
        Scene::Veins => {
            for which in 0..3 {
                vein(c, t, which);
            }
        }
        Scene::Seigaiha => {
            let r = 11.0;
            for row in 0..3 {
                let y = h - 1.0 - (2 - row) as f32 * 4.0;
                let shift = if row % 2 == 0 { 0.0 } else { r } + (t * 0.8 + row as f32 * 1.3).sin() * 3.0;
                for i in 0..count(w, r * 2.0) + 2 {
                    let swell = (t * 1.6 - i as f32 * 0.6 + row as f32).sin() * 0.8;
                    let centre = (i as f32 * r * 2.0 + shift - r, y - swell);
                    c.hollow(centre, r, r * ROUND);
                    for (ring, pigment) in [(1.0, 0.0), (0.66, 0.4), (0.33, 0.2)] {
                        c.arc(centre, r * ring, 0.5, 1.0, ink(pigment, row as f32 * -0.06 + 0.12));
                    }
                }
            }
            twinkle(c, t, 30.0, 0.6, 0.4, 0.2);
        }
        Scene::Bamboo => {
            // whole canes, rooted at the foot of each empty stretch
            for (n, grove) in c.patches(9, 4, 8).into_iter().enumerate() {
                for i in 0..count(grove.w - 16.0, 22.0) {
                    let seed = n * 16 + i;
                    let x = grove.x + 9.0 + i as f32 * 22.0 + chance(seed, 1) * 4.0;
                    let foot = grove.y + grove.h - 1.0;
                    let tall = (grove.h - 5.0) * (0.55 + chance(seed, 2) * 0.45);
                    let bend = (t * 0.9 + seed as f32 * 1.7).sin() * 1.5;
                    let lean = |up: f32| x + bend * (up / tall.max(1.0)).powi(2);
                    let mut up = 0.0;
                    while up < tall {
                        let next = (up + 9.0).min(tall);
                        c.line((lean(up), foot - up), (lean(next), foot - next + 1.5), ink(0.0, 0.1));
                        c.line((lean(up) + 1.0, foot - up), (lean(next) + 1.0, foot - next + 1.5), ink(0.0, 0.1));
                        // a spray of three narrow leaves off the joint
                        let side = if (seed + up as usize / 9) % 2 == 0 { 1.0 } else { -1.0 };
                        let joint = (lean(next), foot - next + 1.0);
                        let flutter = (t * 2.3 + up * 0.2 + seed as f32).sin() * 0.8;
                        for (long, drop) in [(7.0, -2.5), (8.0, 1.0), (5.0, 4.0)] {
                            let end = (joint.0 + side * long, joint.1 + drop + flutter);
                            let middle = ((joint.0 + end.0) / 2.0, (joint.1 + end.1) / 2.0);
                            c.triangle(joint, (middle.0, middle.1 - 1.2), end, ink(0.4, 0.0));
                            c.line(joint, end, ink(0.4, 0.0));
                        }
                        up = next;
                    }
                }
            }
        }
        Scene::Hills => {
            for (n, sky) in c.patches(12, 5, 6).into_iter().enumerate() {
                let (cx, cy) = (sky.x + sky.w / 2.0, sky.y + sky.h / 2.0);
                let room = (sky.w / 2.0 - 11.0).max(0.0);
                match n % 3 {
                    0 => {
                        // the sun going down behind two ridges
                        let sun = (cx, cy - 1.0 + (t * 0.3).sin());
                        c.oval(sun, 7.0, 7.0 * ROUND, ink(0.8, 0.0));
                        for stripe in [1.5, 4.0] {
                            c.cut((sun.0 - 8.0, sun.1 + stripe), (sun.0 + 8.0, sun.1 + stripe));
                        }
                        for x in 0..sky.w as usize {
                            let xf = sky.x + x as f32;
                            let fade = (x as f32 / sky.w * TAU * 0.5).sin();
                            let y = sky.y + sky.h - 1.0 - fade * (4.0 + (xf * 0.12).sin() * 2.0);
                            c.line((xf, y), (xf, sky.y + sky.h - 1.0), ink(0.6, 0.15));
                        }
                    }
                    1 => {
                        // birds going home, in a skein
                        for bird in 0..3 {
                            let off = bird as f32 - 1.0;
                            let x = cx + off * 9.0 + (t * 0.6 + n as f32).sin() * (room - 6.0).max(0.0);
                            let y = cy + off.abs() * 3.0 + (t + bird as f32).sin();
                            let wing = (t * 5.0 + bird as f32).sin() * 2.0;
                            c.line((x - 4.0, y - wing), (x - 1.5, y - 1.0), ink(0.6, 0.0));
                            c.line((x - 1.5, y - 1.0), (x, y + 0.5), ink(0.6, 0.0));
                            c.line((x, y + 0.5), (x + 1.5, y - 1.0), ink(0.6, 0.0));
                            c.line((x + 1.5, y - 1.0), (x + 4.0, y - wing), ink(0.6, 0.0));
                        }
                    }
                    _ => {
                        let x = cx + (t * 0.4 + n as f32).sin() * room;
                        let puff = ink(0.2, 0.35);
                        c.oval((x, cy + 1.5), 9.0, 2.5, puff);
                        c.oval((x - 3.0, cy), 4.0, 3.0, puff);
                        c.oval((x + 2.5, cy - 1.0), 5.0, 4.0, puff);
                    }
                }
            }
        }
        Scene::Pond => {
            for (n, water) in c.patches(16, 5, 6).into_iter().enumerate() {
                // every other stretch has a koi in it, and the rest have lilies
                if n % 2 == 0 {
                    koi(c, t, n / 2, water);
                } else {
                    lily(c, t, n, water);
                }
            }
        }
        Scene::Ocean => {
            twinkle(c, t, 9.0, 0.7, 0.6, -0.2);
            for (n, sea) in c.patches(12, 4, 8).into_iter().enumerate() {
                if n == 0 && sea.h >= 20.0 {
                    let moon = (sea.x + sea.w - 10.0, sea.y + 8.0);
                    c.oval(moon, 7.0, 7.0 * ROUND, ink(0.8, -0.3));
                    c.hollow((moon.0 - 4.0, moon.1 - 2.0), 6.0, 6.0 * ROUND);
                }
                // three swells rolling along the foot of it, each a fine line with a curl
                for wave in 0..3 {
                    let k = wave as f32;
                    let base = sea.y + sea.h - 3.0 - (2.0 - k) * 4.0;
                    let drift = t * (5.0 + k * 2.0) * if wave % 2 == 0 { 1.0 } else { -1.0 };
                    let swell = |x: f32| base + ((x + drift) * 0.22 + k * 2.0).sin() * 1.8;
                    for x in 0..sea.w as usize {
                        let xf = sea.x + x as f32;
                        c.line((xf, swell(xf)), (xf + 1.0, swell(xf + 1.0)), ink(k * 0.2, 0.25 - k * 0.1));
                        if ((xf + drift) * 0.22 + k * 2.0).rem_euclid(TAU) > 4.55 && ((xf + drift) * 0.22 + k * 2.0).rem_euclid(TAU) < 4.9 {
                            c.line((xf, swell(xf) - 1.0), (xf + 2.0, swell(xf) - 1.0), ink(0.6, -0.4));
                        }
                    }
                }
            }
        }
        Scene::Rainfall => {
            for cloud in 0..count(w, 45.0) {
                let x = (chance(cloud, 71) * w + t * 2.0) % (w + 40.0) - 20.0;
                let y = chance(cloud, 73) * 3.0;
                let puff = ink(0.0, 0.45);
                c.oval((x, y), 14.0, 2.5, puff);
                c.oval((x + 4.0, y + 1.0), 8.0, 3.5, puff);
            }
            for drop in 0..count(w, 6.0) {
                let speed = 26.0 + chance(drop, 1) * 24.0;
                let y = (t * speed + chance(drop, 2) * h) % (h + 10.0) - 5.0;
                let x = (chance(drop, 3) * w - y * 0.25).rem_euclid(w);
                c.line((x, y), (x - 0.9, y + 3.5), ink(chance(drop, 4) * 0.6, 0.1));
            }
            for ring in 0..count(w, 18.0) {
                let age = (t * 0.9 + chance(ring, 5)) % 1.0;
                let centre = (chance(ring, 6) * w, h - 2.0 - chance(ring, 7) * 4.0);
                c.arc(centre, 1.0 + age * 8.0, 0.0, 1.0, ink(0.4, age * 0.7));
                if age < 0.18 {
                    c.dot(centre.0 - 2.0, centre.1 - 2.0, ink(0.4, -0.3));
                    c.dot(centre.0 + 2.0, centre.1 - 2.0, ink(0.4, -0.3));
                }
            }
        }
        Scene::Curtains => {
            twinkle(c, t, 7.0, 0.7, 0.8, -0.5);
            for band in 0..3 {
                let b = band as f32;
                for x in 0..w as usize {
                    let xf = x as f32;
                    let top = h * (0.05 + 0.12 * b)
                        + (xf * 0.028 + t * 0.6 + b * 2.0).sin() * 6.0
                        + (xf * 0.011 - t * 0.35).sin() * 5.0;
                    let long = 4.0 + ((xf * 0.16 + t * 1.8 + b).sin() + 1.0) * 4.5;
                    let pigment = b * 0.22 + xf * 0.002 + t * 0.02;
                    // a bright hem, and rays thinning as they fall
                    c.line((xf, top), (xf, top + 1.5), ink(pigment, 0.0));
                    if x % 2 == 0 {
                        c.line((xf, top + 2.0), (xf, top + long * 0.55), ink(pigment, 0.35));
                    }
                    if x % 4 == 0 {
                        c.line((xf, top + long * 0.55), (xf, top + long), ink(pigment, 0.65));
                    }
                }
            }
            for x in 0..w as usize {
                let xf = x as f32;
                let y = h - 3.0 - ((xf * 0.047).sin() * 3.0 + (xf * 0.013).sin() * 5.0).abs();
                c.line((xf, y), (xf, h), ink(0.2, 0.75));
                c.dot(xf, y, ink(0.2, 0.2));
            }
        }
        Scene::Glow => {
            for (jelly, sea) in c.patches(8, 5, 6).into_iter().enumerate() {
                let pulse = (t * 2.0 + jelly as f32 * 1.7).sin();
                let x = sea.x + sea.w / 2.0 + (t * 0.4 + jelly as f32).sin() * (sea.w / 2.0 - 8.0).max(0.0);
                let y = sea.y + 7.0 + ((t * 0.5 + chance(jelly, 2) * TAU).sin() + 1.0) * (sea.h - 20.0).max(0.0) / 2.0;
                let pigment = chance(jelly, 3);
                let (rx, ry) = (6.0 + pulse, 6.0 - pulse * 0.8);
                c.oval((x, y), rx, ry, ink(pigment, 0.1));
                c.hollow((x, y + ry * 0.75), rx * 1.1, ry * 0.7);
                for arm in 0..4 {
                    for step in 0..11 {
                        let s = step as f32;
                        let sway = (t * 3.0 - s * 0.55 + arm as f32).sin() * (0.2 + s * 0.12);
                        c.dot(x - rx * 0.7 + arm as f32 * rx * 0.47 + sway, y + 1.0 + s, ink(pigment, s / 20.0));
                    }
                }
            }
            twinkle(c, t, 7.0, 1.0, 0.8, 0.0);
        }
        Scene::Cracks => {
            for crack in 0..3 {
                let mut at = (chance(crack, 1) * w * 0.3 + crack as f32 * w * 0.33, 0.0);
                let glint = (t * 26.0 + crack as f32 * 55.0) % (h + 70.0) - 10.0;
                let mut step = 0;
                while at.1 < h && step < 400 {
                    let next = (
                        at.0 + (chance(crack + 3, step) - 0.5 + (crack as f32 - 1.0) * 0.3) * 11.0,
                        at.1 + 2.5 + chance(crack + 6, step) * 3.0,
                    );
                    let lit = (1.0 - (next.1 - glint).abs() / 9.0).max(0.0);
                    let gold = if lit > 0.4 { ink(0.2, -lit * 0.4) } else { ink(0.0, 0.0) };
                    let wide = 1.6 + chance(crack + 12, step) * 1.6 + lit;
                    c.stroke(at, next, (wide, wide * 0.85), gold);
                    if chance(crack + 9, step) > 0.8 {
                        let way = chance(crack, step) - 0.5;
                        let elbow = (next.0 + way * 20.0, next.1 + 2.0);
                        c.stroke(next, elbow, (1.4, 1.0), ink(0.4, 0.1));
                        c.line(elbow, (elbow.0 + way * 14.0, elbow.1 + 5.0), ink(0.4, 0.3));
                    }
                    if lit > 0.85 {
                        c.star(next.0 + 4.0, next.1, "\u{2726}", ink(0.2, -0.3));
                    }
                    at = next;
                    step += 1;
                }
            }
            twinkle(c, t, 22.0, 1.0, 0.2, 0.0);
        }
    }
}

/// the character that fills these eight blocks of a cell
fn block(bits: u8) -> char {
    // sixteen patterns are the older quarter blocks, counted as top left, top right,
    // bottom left and bottom right
    const QUARTERS: [char; 16] = [
        ' ', '\u{2598}', '\u{259d}', '\u{2580}', '\u{2596}', '\u{258c}', '\u{259e}', '\u{259b}',
        '\u{2597}', '\u{259a}', '\u{2590}', '\u{259c}', '\u{2584}', '\u{2599}', '\u{259f}', '\u{2588}',
    ];
    const MASKS: [u8; 4] = [0x05, 0x0a, 0x50, 0xa0];
    // and ten more are characters of their own, outside the run of octants
    const ODD: [(u8, char); 10] = [
        (0x01, '\u{1cea8}'),
        (0x02, '\u{1ceab}'),
        (0x03, '\u{1fb82}'),
        (0x14, '\u{1fbe6}'),
        (0x28, '\u{1fbe7}'),
        (0x3f, '\u{1fb85}'),
        (0x40, '\u{1cea3}'),
        (0x80, '\u{1cea0}'),
        (0xc0, '\u{2582}'),
        (0xfc, '\u{2586}'),
    ];
    let quarters = |n: usize| (0..4).filter(|at| n & (1 << at) != 0).fold(0u8, |all, at| all | MASKS[at]);
    if let Some(n) = (0..16).find(|n| quarters(*n) == bits) {
        return QUARTERS[n];
    }
    if let Some((_, glyph)) = ODD.iter().find(|(known, _)| *known == bits) {
        return *glyph;
    }
    let skipped = (0..16).filter(|n| quarters(*n) < bits).count() + ODD.iter().filter(|(known, _)| *known < bits).count();
    char::from_u32(0x1cd00 + u32::from(bits) - skipped as u32).unwrap_or(' ')
}

/// the same eight as braille dots, for a terminal that has no octants
fn dots(bits: u8) -> char {
    const BRAILLE: [u32; 8] = [0x01, 0x08, 0x02, 0x10, 0x04, 0x20, 0x40, 0x80];
    let set: u32 = (0..8).filter(|at| bits & (1 << at) != 0).map(|at| BRAILLE[at]).sum();
    char::from_u32(0x2800 + set).unwrap_or(' ')
}

/// a cell with nothing on it that is not inside a card
fn bare(buf: &Buffer, x: u16, y: u16) -> bool {
    let cell = &buf[(x, y)];
    cell.symbol() == " " && cell.fg == Color::Reset && cell.bg == Color::Reset
}

/// whether there is room round a cell: nothing right beside it, and no word within three
/// columns or a row of it
fn clear(buf: &Buffer, area: Rect, x: u16, y: u16) -> bool {
    let rows = y.saturating_sub(1).max(area.y)..(y + 2).min(area.bottom());
    rows.into_iter().all(|row| {
        (x.saturating_sub(3).max(area.x)..(x + 4).min(area.right())).all(|at| {
            let near = row == y && at.abs_diff(x) == 1;
            bare(buf, at, row) || (!near && (line(buf[(at, row)].symbol()) || buf[(at, row)].symbol() == " "))
        })
    })
}

/// draw the look's scene wherever the window has nothing to say
///
/// `shown` is how much of it has arrived, nought to one: it comes up out of the paper when
/// a look is first put on
pub(crate) fn draw(buf: &mut Buffer, theme: &Theme, area: Rect, seconds: f32, shown: f32) {
    let area = area.intersection(buf.area);
    if area.width < 3 || area.height < 3 {
        return;
    }
    let mut canvas = Canvas::new(area.width, area.height);
    let made = theme.look().recipe();
    // it is scenery, so it stands back from the words; gold on stone is the point of the
    // stone, so it stands back least
    let back = match made.scene {
        Scene::Veins => 0.14,
        Scene::Cracks => 0.28,
        Scene::Pond => 0.22,
        _ if made.light => 0.3,
        _ => 0.45,
    };
    let paper = theme.paper();
    let color = |ink: Ink| {
        let pigment = theme.pigment(ink.pigment);
        let toned = if ink.tone < 0.0 {
            paint::mix(pigment, Color::Rgb(255, 255, 255), -ink.tone)
        } else {
            paint::mix(pigment, paper, ink.tone.min(0.9))
        };
        paint::mix(paper, paint::mix(toned, paper, back), shown)
    };
    canvas.free = (0..area.height)
        .flat_map(|y| (0..area.width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (at, row) = (area.x + x, area.y + y);
            bare(buf, at, row) && clear(buf, area, at, row)
        })
        .collect();
    scene(&mut canvas, made.scene, seconds);
    let free = &canvas.free;
    let place = |at: usize| (area.x + (at % canvas.cells.0) as u16, area.y + (at / canvas.cells.0) as u16);
    for (at, (bits, ink)) in canvas.blocks.iter().enumerate() {
        if *bits == 0 || !free[at] {
            continue;
        }
        let glyph = if theme.coarse { dots(*bits) } else { block(*bits) };
        buf[place(at)].set_char(glyph).set_fg(color(*ink));
    }
    for (x, y, glyph, ink) in &canvas.stars {
        let at = y * canvas.cells.0 + x;
        if free[at] && canvas.blocks[at].0 == 0 {
            buf[place(at)].set_symbol(glyph).set_fg(color(*ink));
        }
    }
}

/// whether a cell is part of a drawn line, which is what a light can run along
fn line(symbol: &str) -> bool {
    symbol
        .chars()
        .next()
        .is_some_and(|c| ('\u{2500}'..='\u{257f}').contains(&c) || matches!(c, '\u{25c6}' | '\u{2727}' | '\u{2218}'))
}

/// a light that crosses the window from corner to corner, catching every line it passes
pub(crate) fn gleam(buf: &mut Buffer, theme: &Theme, area: Rect, seconds: f32) {
    let area = area.intersection(buf.area);
    let light = theme.look().recipe().light;
    let bright = paint::mix(theme.pigment(0.0), Color::Rgb(255, 255, 255), if light { 0.5 } else { 0.8 });
    // a row is about two columns tall, so the band of light runs at a slant
    let across = f32::from(area.width) + f32::from(area.height) * 2.0;
    let at = (seconds * 46.0) % (across + 110.0) - 20.0;
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let far = (f32::from(x - area.x) + f32::from(y - area.y) * 2.0 - at).abs();
            if far >= 14.0 {
                continue;
            }
            let cell = &mut buf[(x, y)];
            if cell.bg == Color::Reset && line(cell.symbol()) {
                cell.fg = paint::mix(cell.fg, bright, 1.0 - far / 14.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looks::Look;

    #[test]
    fn every_look_has_something_to_see_that_moves_and_covers_no_words() {
        let area = Rect::new(0, 0, 100, 30);
        for look in Look::ALL {
            let theme = Theme::of(look);
            let frame = |seconds: f32| {
                let mut buf = Buffer::empty(area);
                buf.set_string(10, 25, "hello there", ratatui::style::Style::default());
                draw(&mut buf, &theme, area, seconds, 1.0);
                buf
            };
            let (first, later) = (frame(1.0), frame(2.7));
            let drawn = first.content.iter().filter(|cell| cell.symbol() != " ").count();
            assert!(drawn > 40, "{} drew {drawn}", look.name());
            assert_ne!(first, later, "{} stands still", look.name());
            let row: String = (9..22).map(|x| first[(x, 25)].symbol()).collect();
            assert_eq!(row, " hello there ", "{}", look.name());
        }
    }

    #[test]
    fn every_way_of_filling_a_cell_has_a_character_of_its_own() {
        let all: std::collections::BTreeSet<char> = (0..=255).map(block).collect();
        assert_eq!(all.len(), 256);
        assert_eq!(block(0x04), '\u{1cd00}');
        assert_eq!(block(0xfe), '\u{1cde5}');
    }

    #[test]
    fn any_size_of_window_is_safe() {
        for look in Look::ALL {
            for (w, h) in [(1u16, 1u16), (3, 3), (40, 12), (400, 110)] {
                let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
                let area = buf.area;
                draw(&mut buf, &Theme::of(look), area, 1234.5, 1.0);
                gleam(&mut buf, &Theme::of(look), area, 1234.5);
            }
        }
    }
}
