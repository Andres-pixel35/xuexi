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
            // Every character of the word, the one shown highlighted.
            let mut x = area.left() + 2;
            for (i, (c, _)) in self.chars.iter().enumerate() {
                let style = if i == self.ch { theme::selected() } else { theme::dim() };
                x = text(buf, area, x, area.top(), &format!(" {c} "), style) + 1;
            }
            let n = self.chars.len();
            text(
                buf,
                area,
                x + 1,
                area.top(),
                &format!("{} of {n}", self.ch + 1),
                theme::dim(),
            );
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
