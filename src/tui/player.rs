//! The stroke animation in the entry screen's left pane.

use std::time::Instant;

use crossterm::event::KeyCode;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::theme;
use super::widgets::{pieces, text};
use crate::dict::Dict;
use crate::error::Result;
use crate::strokes::{self, Drawing, Layer, PAUSE, PAUSE_BETWEEN_CHARS, Speed};
use crate::text::width;

pub struct Player {
    chars: Vec<(char, Drawing)>,
    /// The character being drawn.
    ch: usize,
    /// Strokes of it already drawn; the one after is in progress.
    stroke: usize,
    /// Progress of the current stroke: 0 to 1, then the pause after it.
    t: f32,
    playing: bool,
    started: bool,
    speed: Speed,
    last: Instant,
}

impl Player {
    /// `None` if a character of `text` has no stroke data.
    pub fn new(dict: &Dict, text: &str) -> Result<Option<Player>> {
        let mut chars = Vec::new();
        for c in text.chars() {
            match strokes::load(dict, c)? {
                Some(d) if !d.strokes.is_empty() => chars.push((c, d)),
                _ => return Ok(None),
            }
        }
        Ok(Some(Player {
            chars,
            ch: 0,
            stroke: 0,
            t: 0.0,
            playing: false,
            started: false,
            speed: Speed::Normal,
            last: Instant::now(),
        }))
    }

    pub fn start(&mut self) {
        self.ch = 0;
        self.stroke = 0;
        self.t = 0.0;
        self.playing = true;
        self.started = true;
        self.last = Instant::now();
    }

    /// Back to the finished drawing.
    pub fn stop(&mut self) {
        self.playing = false;
        self.started = false;
    }

    /// Characters in the word: more than one means Tab moves between them.
    pub fn char_count(&self) -> usize {
        self.chars.len()
    }

    /// Shows the next (or previous) character of a word. While animating, it is drawn from its
    /// first stroke.
    pub fn step_char(&mut self, forward: bool) {
        let n = self.chars.len();
        self.ch = if forward {
            (self.ch + 1) % n
        } else {
            (self.ch + n - 1) % n
        };
        self.stroke = 0;
        self.t = 0.0;
        self.playing = self.started;
        self.last = Instant::now();
    }

    pub fn started(&self) -> bool {
        self.started
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    fn count(&self) -> usize {
        self.chars[self.ch].1.strokes.len()
    }

    fn done(&self) -> bool {
        self.ch + 1 == self.chars.len() && self.stroke >= self.count()
    }

    /// Advances with the clock.
    pub fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        if !self.playing {
            return;
        }
        self.t += dt / self.speed.seconds();
        loop {
            let last_of_char = self.stroke + 1 == self.count() && self.ch + 1 < self.chars.len();
            let pause = if last_of_char { PAUSE_BETWEEN_CHARS } else { PAUSE };
            if self.t < 1.0 + pause {
                break;
            }
            self.t -= 1.0 + pause;
            self.next_stroke();
            if self.done() {
                self.playing = false;
                break;
            }
        }
    }

    fn next_stroke(&mut self) {
        self.stroke += 1;
        if self.stroke >= self.count() && self.ch + 1 < self.chars.len() {
            self.ch += 1;
            self.stroke = 0;
        }
    }

    /// Space, Left, Right, r and s. Returns false for other keys.
    pub fn key(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::Char(' ') => {
                if self.done() {
                    self.start();
                } else {
                    self.playing = !self.playing;
                    self.last = Instant::now();
                }
            }
            // Stepping pauses and shows the stepped-to stroke whole, in the accent.
            KeyCode::Right => {
                self.playing = false;
                if self.done() {
                    return true;
                }
                if self.t >= 1.0 {
                    self.next_stroke();
                    if self.done() {
                        return true;
                    }
                }
                self.t = 1.0;
            }
            KeyCode::Left => {
                self.playing = false;
                if self.done() {
                    self.stroke = self.count() - 1;
                } else if self.stroke > 0 {
                    self.stroke -= 1;
                } else if self.ch > 0 {
                    self.ch -= 1;
                    self.stroke = self.count() - 1;
                }
                self.t = 1.0;
            }
            KeyCode::Char('r') | KeyCode::Char('a') => self.start(),
            KeyCode::Char('s') => self.speed = self.speed.next(),
            _ => return false,
        }
        self.started = true;
        true
    }

    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        let space = if self.playing {
            "pause"
        } else if self.done() {
            "replay"
        } else {
            "play"
        };
        let mut keys = vec![
            ("Space", space),
            ("Left/Right", "stroke"),
            ("r", "replay"),
            ("s", "speed"),
            ("Esc", "stop"),
        ];
        if self.chars.len() > 1 {
            keys.insert(2, ("Tab", "character"));
        }
        keys
    }

    /// Draws the left pane: the character on rows 1 to 16 and the state on row 18.
    pub fn draw(&self, buf: &mut Buffer, area: Rect) {
        let (c, drawing) = &self.chars[self.ch];
        let cells = if self.started {
            drawing.cells(self.stroke, self.t.min(1.0), true)
        } else {
            drawing.cells(drawing.strokes.len(), 0.0, false)
        };
        draw_cells(buf, area.left(), area.top() + 1, &cells);
        if self.chars.len() > 1 {
            self.draw_strip(buf, area);
        }
        if !self.started {
            text(
                buf,
                area,
                area.left() + 2,
                area.top() + 18,
                if self.chars.len() > 1 {
                    "a strokes   Tab next character"
                } else {
                    "Press a to see the stroke order"
                },
                theme::dim(),
            );
            return;
        }
        let n = self.count();
        let state = if self.done() {
            format!("{n} strokes")
        } else {
            format!("Stroke {} of {n}", self.stroke + 1)
        };
        let word = if self.chars.len() > 1 {
            format!("{c}  ")
        } else {
            String::new()
        };
        let mut what = if self.done() {
            "   done"
        } else if self.playing {
            "   playing"
        } else {
            "   paused"
        }
        .to_string();
        if self.speed != Speed::Normal {
            what.push_str(&format!(", {}", self.speed.name()));
        }
        pieces(
            buf,
            area,
            area.left() + 2,
            area.top() + 18,
            &[
                (&word, theme::fg()),
                (&state, theme::accent_bold()),
                (&what, theme::dim()),
            ],
        );
    }
}

impl Player {
    /// Row 0 of a word: its characters, the one shown highlighted, and `3 of 9` at the right.
    /// A word too long for the row shows a window around the current character, with … where
    /// characters are left out.
    fn draw_strip(&self, buf: &mut Buffer, area: Rect) {
        let count = format!("{} of {}", self.ch + 1, self.chars.len());
        let right = area.left() + PANE_WIDTH;
        let count_x = right.saturating_sub(width(&count) as u16);
        text(buf, area, count_x, area.top(), &count, theme::dim());
        let x0 = area.left() + 2;
        let room = count_x.saturating_sub(x0 + 2) as usize;
        let (step, shown) = strip(self.chars.len(), self.ch, room);
        let mut x = x0;
        for i in shown.clone() {
            let cut = (i == shown.start && i > 0) || (i + 1 == shown.end && shown.end < self.chars.len());
            let (cell, style) = if cut {
                (" … ".to_string(), theme::dim())
            } else if i == self.ch {
                (format!(" {} ", self.chars[i].0), theme::selected())
            } else {
                (format!(" {} ", self.chars[i].0), theme::dim())
            };
            text(buf, area, x, area.top(), &cell, style);
            x += step;
        }
    }
}

/// The left pane's width: the 32 cells of a drawing and a margin.
const PANE_WIDTH: u16 = 33;
/// A character in the strip, ` 汉 `, takes this many cells.
const CELL: usize = 4;

/// Lays out a word's `n` characters in `room` cells, with `ch` the current one: the distance
/// from one character to the next (a gap between them when they all fit with one), and the
/// characters shown. When they don't all fit, the window is centred on `ch` where it can be;
/// its first and last places become … when characters are left out on that side.
fn strip(n: usize, ch: usize, room: usize) -> (u16, std::ops::Range<usize>) {
    let fits = |step: usize| n * step - (step - CELL) <= room;
    if fits(CELL + 1) {
        return (CELL as u16 + 1, 0..n);
    }
    let slots = (room / CELL).max(1);
    if n <= slots {
        return (CELL as u16, 0..n);
    }
    let start = ch.saturating_sub(slots / 2).min(n - slots);
    (CELL as u16, start..start + slots)
}

pub fn layer_style(layer: Layer) -> Style {
    match layer {
        Layer::Outline => theme::dim(),
        Layer::Drawn => theme::fg(),
        Layer::Current => theme::accent(),
    }
}

pub fn draw_cells(buf: &mut Buffer, x: u16, y: u16, cells: &strokes::Cells) {
    for (row, line) in cells.iter().enumerate() {
        for (col, cell) in line.iter().enumerate() {
            if let Some((ch, layer)) = cell {
                let pos = (x + col as u16, y + row as u16);
                if buf.area.contains(pos.into()) {
                    buf[pos].set_char(*ch).set_style(layer_style(*layer));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_keeps_the_current_character_in_view() {
        // Five with a gap in 23 cells (the room beside `1 of 5`).
        assert_eq!(strip(5, 0, 24), (5, 0..5));
        // Too many for gaps: side by side.
        assert_eq!(strip(5, 0, 23), (4, 0..5));
        // Nine in room for five: a window around the current one, inside the word.
        assert_eq!(strip(9, 0, 21), (4, 0..5));
        assert_eq!(strip(9, 4, 21), (4, 2..7));
        assert_eq!(strip(9, 8, 21), (4, 4..9));
    }

    fn player(word: &str, ch: usize) -> Player {
        Player {
            chars: word.chars().map(|c| (c, Drawing { strokes: Vec::new() })).collect(),
            ch,
            stroke: 0,
            t: 0.0,
            playing: false,
            started: false,
            speed: Speed::Normal,
            last: Instant::now(),
        }
    }

    /// The strip row as text, and the highlighted text in it.
    fn strip_row(p: &Player) -> (String, String) {
        let area = Rect::new(0, 0, 40, 20);
        let mut buf = Buffer::empty(area);
        p.draw_strip(&mut buf, area);
        let mut row = String::new();
        let mut selected = String::new();
        for x in 0..area.width {
            let cell = &buf[(x, 0)];
            row.push_str(cell.symbol());
            if cell.modifier.contains(ratatui::style::Modifier::REVERSED) {
                selected.push_str(cell.symbol());
            }
        }
        (row, selected)
    }

    #[test]
    fn long_words_show_the_count_and_the_current_character() {
        for ch in 0..9 {
            let (row, selected) = strip_row(&player("阿坝藏族羌族自治州", ch));
            let want = "阿坝藏族羌族自治州".chars().nth(ch).unwrap().to_string();
            assert!(row.contains(&format!("{} of 9", ch + 1)), "{row}");
            assert_eq!(selected.trim(), want, "{row}");
            // Nothing is drawn past the pane.
            assert!(
                row[row.char_indices().nth(PANE_WIDTH as usize).unwrap().0..]
                    .trim()
                    .is_empty(),
                "{row}"
            );
        }
        let (row, _) = strip_row(&player("阿坝藏族羌族自治州", 4));
        assert_eq!(row.matches('…').count(), 2, "{row}");
        // A short word keeps its gaps.
        let (row, selected) = strip_row(&player("你好", 1));
        assert!(row.starts_with("   你    好 ") && row.contains("2 of 2"), "{row}");
        assert_eq!(selected.trim(), "好");
    }
}
