//! Stroke order drawings from Make Me a Hanzi, rasterised for the terminal.
//!
//! A character takes 32×16 cells. Each cell shows a sextant (2×3 blocks,
//! U+1FB00 to U+1FB3B), so the drawing is 64×48 pixels; with cells about
//! twice as tall as wide the pixels come out square. A stroke is revealed
//! along its centre line (its median): every pixel of the outline knows how
//! far along the median it lies.

use crate::dict::Dict;
use crate::error::{Result, err};

pub const COLS: usize = 32;
pub const ROWS: usize = 16;
const W: usize = COLS * 2;
const H: usize = ROWS * 3;
/// Samples per pixel side; a pixel is set when enough samples fall inside.
const SS: usize = 3;
const MIN_SAMPLES: usize = 4;

/// One stroke: its pixels (index `y * W + x`) and how far along the stroke
/// each lies, from 0 to 1.
pub struct Stroke {
    pixels: Vec<(usize, f32)>,
}

pub struct Drawing {
    pub strokes: Vec<Stroke>,
}

/// How fast strokes are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum Speed {
    Slow,
    #[default]
    Normal,
    Fast,
}

impl Speed {
    /// Seconds to draw one stroke.
    pub fn seconds(self) -> f32 {
        match self {
            Speed::Slow => 1.0,
            Speed::Normal => 0.5,
            Speed::Fast => 0.25,
        }
    }

    pub fn next(self) -> Speed {
        match self {
            Speed::Slow => Speed::Normal,
            Speed::Normal => Speed::Fast,
            Speed::Fast => Speed::Slow,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Speed::Slow => "slow",
            Speed::Normal => "normal",
            Speed::Fast => "fast",
        }
    }
}

/// Pause after a stroke, as a share of a stroke's time; longer after the
/// last stroke of a character that another follows.
pub const PAUSE: f32 = 0.3;
pub const PAUSE_BETWEEN_CHARS: f32 = 1.5;

/// What a cell shows. One colour per cell: a cell touched by the current
/// stroke takes the accent; otherwise drawn strokes hide the outline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Outline,
    Drawn,
    Current,
}

pub type Cells = Vec<Vec<Option<(char, Layer)>>>;

/// The drawing of a character, or `None` without stroke data.
pub fn load(dict: &Dict, ch: char) -> Result<Option<Drawing>> {
    let mut stmt = dict.db.prepare_cached("SELECT data FROM strokes WHERE char = ?1")?;
    let mut rows = stmt.query([ch.to_string()])?;
    match rows.next()? {
        Some(row) => Ok(Some(parse(&row.get::<_, String>(0)?)?)),
        None => Ok(None),
    }
}

/// A still picture of `ch`, `rows` cells tall and `2 * rows` wide (square, like the drawing
/// above), as lines of sextants. `None` when there is no stroke data for it.
pub fn glyph(dict: &Dict, ch: char, rows: usize) -> Result<Option<Vec<String>>> {
    let mut stmt = dict.db.prepare_cached("SELECT data FROM strokes WHERE char = ?1")?;
    let mut found = stmt.query([ch.to_string()])?;
    let Some(row) = found.next()? else {
        return Ok(None);
    };
    let g: Graphic = serde_json::from_str(&row.get::<_, String>(0)?)?;
    let (w, h) = (rows * 4, rows * 3);
    // The outlines come in the 64×48 pixels of the full drawing; this one is `rows / ROWS` of it.
    let scale = rows as f32 / ROWS as f32;
    let mut on = vec![false; w * h];
    for path in &g.strokes {
        let polys: Vec<Vec<(f32, f32)>> = outline(path)?
            .into_iter()
            .map(|p| p.into_iter().map(|(x, y)| (x * scale, y * scale)).collect())
            .collect();
        // Strokes are thinner here than in the full drawing: a pixel a quarter covered counts.
        for (i, hit) in coverage(&polys, (w, h), 2).into_iter().enumerate() {
            on[i] |= hit;
        }
    }
    let lines = (0..rows)
        .map(|row| (0..rows * 2).map(|col| cell(&on, w, (col, row))).collect())
        .collect();
    Ok(Some(lines))
}

/// The sextant of cell (`col`, `row`) of a pixel grid `w` pixels wide.
fn cell(on: &[bool], w: usize, (col, row): (usize, usize)) -> char {
    let bits = (0..6).fold(0u8, |acc, i| {
        let (x, y) = (col * 2 + i % 2, row * 3 + i / 2);
        acc | (u8::from(on[y * w + x]) << i)
    });
    sextant(bits)
}

type Poly = Vec<(f32, f32)>;

/// A punctuation mark at the size of the characters, as `ROWS` lines of sextants as wide as its
/// ink, set where it sits beside a character (a comma low, a quote high). `None` for a mark
/// without a shape here.
pub fn mark(c: char) -> Option<Vec<String>> {
    let parts = mark_parts(c)?;
    let mut on = vec![false; W * H];
    // Each part on its own, so parts that overlap add up instead of cancelling (even-odd).
    for part in &parts {
        for (i, hit) in coverage(std::slice::from_ref(part), (W, H), MIN_SAMPLES)
            .into_iter()
            .enumerate()
        {
            on[i] |= hit;
        }
    }
    let used = |col: usize| (0..H).any(|y| on[y * W + col * 2] || on[y * W + col * 2 + 1]);
    let first = (0..COLS).find(|&col| used(col))?;
    let last = (0..COLS).rfind(|&col| used(col))?;
    Some(
        (0..ROWS)
            .map(|row| (first..=last).map(|col| cell(&on, W, (col, row))).collect())
            .collect(),
    )
}

/// The shapes of the marks, in the pixels of a character's 64×48 box (y down): characters run
/// from about row 3 to row 45, so marks that sit on the line end near 45 and strokes are 3 to
/// 4 pixels thick, like the characters'.
fn mark_parts(c: char) -> Option<Vec<Poly>> {
    use unicode_normalization::UnicodeNormalization;
    // Full-width forms (！，（) come out of NFKC as their ASCII twins; 「 from ｢.
    let mut n = c.nfkc();
    let c = match (n.next(), n.next()) {
        (Some(one), None) => one,
        _ => c,
    };
    let mut p = Vec::new();
    match c {
        '.' => p.push(disc((5.0, 41.0), 3.5)),
        ',' => comma(&mut p, (5.0, 39.0)),
        '。' => line(&mut p, &arc((8.0, 38.5), (5.5, 5.5), (0.0, 360.0)), 2.5),
        '、' => line(&mut p, &[(4.0, 34.0), (10.0, 42.0)], 4.0),
        ':' => p.extend([disc((5.0, 18.0), 3.5), disc((5.0, 38.0), 3.5)]),
        ';' => {
            p.push(disc((5.0, 18.0), 3.5));
            comma(&mut p, (5.0, 38.0));
        }
        '!' => p.extend([
            vec![(2.0, 4.0), (9.0, 4.0), (7.0, 31.0), (4.0, 31.0)],
            disc((5.5, 40.0), 3.5),
        ]),
        '?' => {
            let mut hook = arc((12.0, 13.0), (8.0, 8.0), (180.0, 420.0));
            hook.extend([(12.0, 26.0), (12.0, 31.0)]);
            line(&mut p, &hook, 4.0);
            p.push(disc((12.0, 40.0), 3.5));
        }
        '(' | ')' => line(&mut p, &arc((22.0, 24.0), (14.0, 22.0), (120.0, 240.0)), 3.5),
        '[' | ']' => line(&mut p, &[(13.0, 4.0), (5.0, 4.0), (5.0, 44.0), (13.0, 44.0)], 3.5),
        '〔' | '〕' => line(&mut p, &[(14.0, 5.0), (8.0, 11.0), (8.0, 37.0), (14.0, 43.0)], 3.5),
        '【' | '】' => p.push(vec![
            (17.0, 4.0),
            (4.0, 4.0),
            (4.0, 44.0),
            (17.0, 44.0),
            (10.0, 37.0),
            (10.0, 11.0),
        ]),
        '「' | '」' => line(&mut p, &[(15.0, 5.0), (5.0, 5.0), (5.0, 27.0)], 3.5),
        '『' | '』' => {
            let outline = [
                (16.0, 3.0),
                (3.0, 3.0),
                (3.0, 28.0),
                (9.0, 28.0),
                (9.0, 9.0),
                (16.0, 9.0),
                (16.0, 3.0),
            ];
            line(&mut p, &outline, 2.5);
        }
        '〈' | '〉' | '<' | '>' => line(&mut p, &[(13.0, 6.0), (4.0, 24.0), (13.0, 42.0)], 3.0),
        '《' | '》' => {
            line(&mut p, &[(13.0, 6.0), (4.0, 24.0), (13.0, 42.0)], 3.0);
            line(&mut p, &[(20.0, 6.0), (11.0, 24.0), (20.0, 42.0)], 3.0);
        }
        '’' | '‘' => comma(&mut p, (5.0, 8.0)),
        '”' | '“' => {
            comma(&mut p, (5.0, 8.0));
            comma(&mut p, (14.0, 8.0));
        }
        '\'' => line(&mut p, &[(4.0, 4.0), (4.0, 14.0)], 3.5),
        '"' => {
            line(&mut p, &[(4.0, 4.0), (4.0, 14.0)], 3.5);
            line(&mut p, &[(11.0, 4.0), (11.0, 14.0)], 3.5);
        }
        '…' | '⋯' => p.extend([4.0, 14.0, 24.0].map(|x| disc((x, 24.0), 3.0))),
        '—' | '―' | '─' => line(&mut p, &[(2.0, 24.0), (61.0, 24.0)], 3.0),
        '–' => line(&mut p, &[(2.0, 24.0), (30.0, 24.0)], 3.0),
        '-' | '‐' | '‑' => line(&mut p, &[(2.0, 24.0), (14.0, 24.0)], 3.0),
        '~' => {
            let mut wave = arc((8.0, 24.0), (6.0, 4.5), (180.0, 360.0));
            wave.extend(arc((20.0, 24.0), (6.0, 4.5), (180.0, 0.0)));
            line(&mut p, &wave, 3.0);
        }
        '·' | '・' | '•' | '‧' => p.push(disc((5.0, 24.0), 3.0)),
        '/' => line(&mut p, &[(14.0, 4.0), (3.0, 44.0)], 3.5),
        _ => return None,
    }
    // Closing marks are their opening twins turned half round about the shape's middle.
    let turn = match c {
        ')' | ']' | '〕' | '】' | '」' | '』' | '〉' | '>' | '》' => Some(24.0),
        '‘' | '“' => Some(11.0),
        _ => None,
    };
    if let Some(cy) = turn {
        let xs = p.iter().flatten().map(|q| q.0);
        let cx = (xs.clone().fold(f32::MAX, f32::min) + xs.fold(f32::MIN, f32::max)) / 2.0;
        for q in p.iter_mut().flatten() {
            *q = (2.0 * cx - q.0, 2.0 * cy - q.1);
        }
    }
    Some(p)
}

fn disc((x, y): (f32, f32), r: f32) -> Poly {
    arc((x, y), (r, r), (0.0, 360.0))
}

/// Points along an ellipse from angle `a` to `b` in degrees (0 is right, 90 is down).
fn arc((x, y): (f32, f32), (rx, ry): (f32, f32), (a, b): (f32, f32)) -> Vec<(f32, f32)> {
    (0..=24)
        .map(|i| {
            let t = (a + (b - a) * i as f32 / 24.0).to_radians();
            (x + rx * t.cos(), y + ry * t.sin())
        })
        .collect()
}

/// A stroke `t` pixels thick through the points, with round joins and ends.
fn line(parts: &mut Vec<Poly>, pts: &[(f32, f32)], t: f32) {
    for w in pts.windows(2) {
        let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
        let len = (dx * dx + dy * dy).sqrt().max(f32::EPSILON);
        let (nx, ny) = (-dy / len * t / 2.0, dx / len * t / 2.0);
        parts.push(vec![
            (w[0].0 + nx, w[0].1 + ny),
            (w[1].0 + nx, w[1].1 + ny),
            (w[1].0 - nx, w[1].1 - ny),
            (w[0].0 - nx, w[0].1 - ny),
        ]);
    }
    parts.extend(pts.iter().map(|&q| disc(q, t / 2.0)));
}

/// A dot with a tail down and to the left, as in , and ’.
fn comma(parts: &mut Vec<Poly>, (x, y): (f32, f32)) {
    parts.push(disc((x, y), 3.5));
    line(
        parts,
        &[(x + 2.5, y + 1.0), (x + 1.5, y + 5.0), (x - 2.0, y + 8.5)],
        2.5,
    );
}

/// Which pixels of a `w`×`h` grid the polygons (even-odd) cover: at least `min` of the
/// pixel's `SS`×`SS` samples.
fn coverage(polys: &[Vec<(f32, f32)>], (w, h): (usize, usize), min: usize) -> Vec<bool> {
    let mut hits = vec![0u8; w * h];
    let mut xs: Vec<f32> = Vec::new();
    for sy in 0..h * SS {
        let y = (sy as f32 + 0.5) / SS as f32;
        xs.clear();
        for poly in polys {
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                if (a.1 <= y) != (b.1 <= y) {
                    xs.push(a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0));
                }
            }
        }
        xs.sort_by(f32::total_cmp);
        for span in xs.chunks(2).filter(|s| s.len() == 2) {
            // Samples whose centre lies inside the span.
            let first = ((span[0] * SS as f32) - 0.5).ceil().max(0.0) as usize;
            let last = ((span[1] * SS as f32) - 0.5).floor().min((w * SS - 1) as f32);
            if last < 0.0 {
                continue;
            }
            for sx in first..=last as usize {
                hits[(sy / SS) * w + sx / SS] += 1;
            }
        }
    }
    hits.iter().map(|&n| n as usize >= min).collect()
}

#[derive(serde::Deserialize)]
struct Graphic {
    strokes: Vec<String>,
    medians: Vec<Vec<[f32; 2]>>,
}

pub fn parse(json: &str) -> Result<Drawing> {
    let g: Graphic = serde_json::from_str(json)?;
    let strokes = g
        .strokes
        .iter()
        .zip(&g.medians)
        .map(|(path, median)| {
            Ok(raster(
                &outline(path)?,
                &median.iter().map(|&p| to_pixels(p)).collect::<Vec<_>>(),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Drawing { strokes })
}

/// Make Me a Hanzi draws in a 1024 box with y pointing up and the top at 900.
fn to_pixels([x, y]: [f32; 2]) -> (f32, f32) {
    (x * W as f32 / 1024.0, (900.0 - y) * H as f32 / 1024.0)
}

/// The closed polygons of an SVG path with absolute M, L, Q, C and Z, in
/// pixel coordinates. Curves are cut into short lines.
fn outline(path: &str) -> Result<Vec<Vec<(f32, f32)>>> {
    let mut polys: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut cur: Vec<(f32, f32)> = Vec::new();
    let mut nums: Vec<f32> = Vec::new();
    let mut cmd = ' ';
    // Splits "M 1 2 Q3 4 5 6" into commands and numbers.
    let mut tokens = Vec::new();
    let mut word = String::new();
    for c in path.chars() {
        if c.is_ascii_alphabetic() || c.is_whitespace() || c == ',' {
            if !word.is_empty() {
                tokens.push(std::mem::take(&mut word));
            }
            if c.is_ascii_alphabetic() {
                tokens.push(c.to_string());
            }
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        tokens.push(word);
    }
    let bad = || err("Stroke data has a path this version cannot read. Run xuexi setup again.");
    let flush = |cmd: char, nums: &mut Vec<f32>, cur: &mut Vec<(f32, f32)>, polys: &mut Vec<Vec<(f32, f32)>>| {
        let pts: Vec<(f32, f32)> = nums
            .chunks(2)
            .filter(|c| c.len() == 2)
            .map(|c| to_pixels([c[0], c[1]]))
            .collect();
        nums.clear();
        let last = cur.last().copied().unwrap_or((0.0, 0.0));
        match (cmd, pts.as_slice()) {
            ('M', [p, rest @ ..]) => {
                if cur.len() > 2 {
                    polys.push(std::mem::take(cur));
                }
                cur.clear();
                cur.push(*p);
                cur.extend_from_slice(rest);
            }
            ('L', pts) => cur.extend_from_slice(pts),
            ('Q', pts) => {
                let mut from = last;
                for q in pts.chunks(2).filter(|q| q.len() == 2) {
                    for i in 1..=8 {
                        let t = i as f32 / 8.0;
                        let u = 1.0 - t;
                        cur.push((
                            u * u * from.0 + 2.0 * u * t * q[0].0 + t * t * q[1].0,
                            u * u * from.1 + 2.0 * u * t * q[0].1 + t * t * q[1].1,
                        ));
                    }
                    from = q[1];
                }
            }
            ('C', pts) => {
                let mut from = last;
                for c in pts.chunks(3).filter(|c| c.len() == 3) {
                    for i in 1..=10 {
                        let t = i as f32 / 10.0;
                        let u = 1.0 - t;
                        let (a, b, c2, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        cur.push((
                            a * from.0 + b * c[0].0 + c2 * c[1].0 + d * c[2].0,
                            a * from.1 + b * c[0].1 + c2 * c[1].1 + d * c[2].1,
                        ));
                    }
                    from = c[2];
                }
            }
            ('Z', _) => {
                if cur.len() > 2 {
                    polys.push(std::mem::take(cur));
                }
                cur.clear();
            }
            (' ', []) => {}
            _ => return false,
        }
        true
    };
    for t in tokens {
        if let Ok(n) = t.parse::<f32>() {
            nums.push(n);
        } else {
            if !flush(cmd, &mut nums, &mut cur, &mut polys) {
                return Err(bad());
            }
            cmd = t.chars().next().unwrap_or(' ');
            if !matches!(cmd, 'M' | 'L' | 'Q' | 'C' | 'Z') {
                return Err(bad());
            }
        }
    }
    if !flush(cmd, &mut nums, &mut cur, &mut polys) {
        return Err(bad());
    }
    if cur.len() > 2 {
        polys.push(cur);
    }
    Ok(polys)
}

/// Fills the polygons (even-odd) and gives each pixel its place along the median.
fn raster(polys: &[Vec<(f32, f32)>], median: &[(f32, f32)]) -> Stroke {
    let hits = coverage(polys, (W, H), MIN_SAMPLES);
    // Lengths along the median.
    let mut cum = vec![0.0f32];
    for w in median.windows(2) {
        let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
        cum.push(cum.last().unwrap() + d);
    }
    let total = cum.last().copied().unwrap_or(0.0).max(f32::EPSILON);
    let along = |px: f32, py: f32| -> f32 {
        if median.len() < 2 {
            return 0.0;
        }
        let mut best = (f32::MAX, 0.0);
        for (i, w) in median.windows(2).enumerate() {
            let (ax, ay, bx, by) = (w[0].0, w[0].1, w[1].0, w[1].1);
            let len2 = (bx - ax).powi(2) + (by - ay).powi(2);
            let t = if len2 > 0.0 {
                (((px - ax) * (bx - ax) + (py - ay) * (by - ay)) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (qx, qy) = (ax + t * (bx - ax), ay + t * (by - ay));
            let d = (px - qx).powi(2) + (py - qy).powi(2);
            if d < best.0 {
                best = (d, (cum[i] + t * len2.sqrt()) / total);
            }
        }
        best.1
    };
    let pixels = hits
        .iter()
        .enumerate()
        .filter(|(_, on)| **on)
        .map(|(i, _)| (i, along((i % W) as f32 + 0.5, (i / W) as f32 + 0.5)))
        .collect();
    Stroke { pixels }
}

/// The sextant for six pixels, bit 0 top left, bit 1 top right, then the
/// middle and bottom rows.
pub fn sextant(bits: u8) -> char {
    match bits & 63 {
        0 => ' ',
        21 => '▌',
        42 => '▐',
        63 => '█',
        b => {
            let skip = (b > 21) as u32 + (b > 42) as u32;
            char::from_u32(0x1FB00 + b as u32 - 1 - skip).unwrap_or('?')
        }
    }
}

impl Drawing {
    /// The cells with strokes `0..done` drawn, stroke `done` drawn up to
    /// `t` (0 to 1), and, if `outline`, the rest shown faintly.
    pub fn cells(&self, done: usize, t: f32, outline: bool) -> Cells {
        let mut layer = vec![None::<Layer>; W * H];
        if outline {
            for s in &self.strokes {
                for &(i, _) in &s.pixels {
                    layer[i] = Some(Layer::Outline);
                }
            }
        }
        for s in self.strokes.iter().take(done) {
            for &(i, _) in &s.pixels {
                layer[i] = Some(Layer::Drawn);
            }
        }
        if let Some(s) = self.strokes.get(done) {
            for &(i, along) in &s.pixels {
                if along <= t {
                    layer[i] = Some(Layer::Current);
                }
            }
        }
        let mut cells = vec![vec![None; COLS]; ROWS];
        for (row, line) in cells.iter_mut().enumerate() {
            for (col, cell) in line.iter_mut().enumerate() {
                let px = |dx: usize, dy: usize| layer[(row * 3 + dy) * W + col * 2 + dx];
                let all = [px(0, 0), px(1, 0), px(0, 1), px(1, 1), px(0, 2), px(1, 2)];
                let top = all.iter().flatten().max_by_key(|l| **l as u8).copied();
                let Some(top) = top else { continue };
                // The cell's colour is its highest layer; drawn pixels show
                // with the current stroke, and the outline only on its own.
                let bits = all.iter().enumerate().fold(0u8, |acc, (i, l)| {
                    let on = match (top, l) {
                        (_, None) => false,
                        (Layer::Outline, _) => true,
                        (_, Some(l)) => *l != Layer::Outline,
                    };
                    acc | ((on as u8) << i)
                });
                *cell = Some((sextant(bits), top));
            }
        }
        cells
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sextants() {
        assert_eq!(sextant(0), ' ');
        assert_eq!(sextant(1), '\u{1FB00}');
        assert_eq!(sextant(20), '\u{1FB13}');
        assert_eq!(sextant(22), '\u{1FB14}');
        assert_eq!(sextant(41), '\u{1FB27}');
        assert_eq!(sextant(43), '\u{1FB28}');
        assert_eq!(sextant(62), '\u{1FB3B}');
        assert_eq!(sextant(21), '▌');
    }

    #[test]
    fn a_square_stroke_fills_and_reveals_left_to_right() {
        // A square from x 256 to 768, y 644 to 132 (screen x 16..48, y 12..36 px).
        let json = r#"{"strokes":["M 256 644 L 768 644 L 768 132 L 256 132 Z"],"medians":[[[256,388],[768,388]]]}"#;
        let d = parse(json).unwrap();
        assert_eq!(d.strokes[0].pixels.len(), 32 * 24);
        let half = d.cells(0, 0.5, true);
        // Left half drawn in the accent, right half still outline.
        assert_eq!(half[6][10], Some(('█', Layer::Current)));
        assert_eq!(half[6][20], Some(('█', Layer::Outline)));
        let done = d.cells(1, 0.0, false);
        assert_eq!(done[6][20], Some(('█', Layer::Drawn)));
        assert_eq!(done[0][0], None);
    }

    #[test]
    fn marks_are_drawn_at_the_characters_size_where_they_sit() {
        // The rows that have ink.
        let inked = |c: char| -> Vec<usize> {
            let m = mark(c).unwrap();
            assert_eq!(m.len(), ROWS);
            (0..ROWS).filter(|&r| m[r].chars().any(|ch| ch != ' ')).collect()
        };
        // A comma sits low, a quote high, a question mark runs from top to bottom.
        assert!(inked('，').iter().all(|&r| r >= 11));
        assert!(inked('“').iter().all(|&r| r <= 5));
        assert!(inked('？').len() >= 12);
        // Full-width marks and their ASCII twins look alike; closing marks turn the opening ones.
        assert_eq!(mark('？'), mark('?'));
        assert_eq!(mark('（'), mark('('));
        let turned = |c: char| -> Vec<String> {
            let mut m = mark(c).unwrap();
            m.reverse();
            m.iter().map(|l| l.chars().rev().map(turn_cell).collect()).collect()
        };
        assert_eq!(turned('「'), mark('」').unwrap());
        assert_eq!(turned('《'), mark('》').unwrap());
        assert_eq!(mark('%'), None);
    }

    /// A sextant turned half round.
    fn turn_cell(ch: char) -> char {
        let bits = (0..64u8).find(|&b| sextant(b) == ch).unwrap();
        sextant((0..6).fold(0, |acc, i| acc | (((bits >> i) & 1) << (5 - i))))
    }
}
