//! The Progress tab: known and learning by HSK level.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::theme;
use super::widgets::{text, text_right};
use crate::dict::Dict;
use crate::entry::level_name;
use crate::error::Result;
use crate::progress::{self, LevelCount};
use crate::setup::thousands;

const BAR: usize = 30;

pub struct ProgressTab {
    words: bool,
    sel: usize,
}

/// What a key asks the app to do.
pub enum Action {
    None,
    /// List the entries of a level: (level, words).
    List(u8, bool),
}

impl ProgressTab {
    pub fn new() -> ProgressTab {
        ProgressTab { words: false, sel: 0 }
    }

    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        let list = if self.words {
            "list its words"
        } else {
            "list its characters"
        };
        vec![("Up/Down", "level"), ("Enter", list), ("c / w", "characters / words")]
    }

    pub fn key(&mut self, key: KeyEvent) -> Action {
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.sel = (self.sel + 1).min(6),
            KeyCode::Up | KeyCode::Char('k') => self.sel = self.sel.saturating_sub(1),
            KeyCode::Home => self.sel = 0,
            KeyCode::End => self.sel = 6,
            KeyCode::Char('c') => self.words = false,
            KeyCode::Char('w') => self.words = true,
            KeyCode::Enter => return Action::List(self.sel as u8 + 1, self.words),
            _ => {}
        }
        Action::None
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect, dict: &Dict) -> Result<()> {
        let tab = |on: bool| if on { theme::selected() } else { theme::dim() };
        let x = text(buf, area, 1, 2, " Characters ", tab(!self.words));
        text(buf, area, x, 2, " Words ", tab(self.words));
        text(buf, area, 1, 4, "Level", theme::dim());
        text(buf, area, 14, 4, "Known and learning", theme::dim());
        text_right(buf, area, 53, 4, "Known", theme::dim());
        text_right(buf, area, 65, 4, "Learning", theme::dim());
        text_right(buf, area, 77, 4, "In level", theme::dim());
        let counts = progress::level_counts(dict, self.words)?;
        for (i, c) in counts.iter().enumerate().take(7) {
            let y = 6 + 2 * i as u16;
            let style = if i == self.sel { theme::selected() } else { theme::fg() };
            text(buf, area, 1, y, &format!(" {:<9}", level_name(c.level)), style);
            draw_bar(buf, area, y, c);
            text_right(buf, area, 53, y, &thousands(c.known), theme::fg());
            text_right(buf, area, 65, y, &thousands(c.learning), theme::fg());
            text_right(buf, area, 77, y, &thousands(c.in_level), theme::fg());
        }
        let x = text(buf, area, 14, 20, "█ known", theme::ok());
        let x = text(buf, area, x, 20, "   ▒ learning", theme::accent());
        text(buf, area, x, 20, "   · new", theme::dim());
        Ok(())
    }
}

/// Known, then learning, then new, out of the level's entries.
fn draw_bar(buf: &mut Buffer, area: Rect, y: u16, c: &LevelCount) {
    // Rounded, but anything above zero shows at least one cell.
    let cells = |n: usize| {
        if c.in_level == 0 || n == 0 {
            0
        } else {
            ((n * BAR + c.in_level / 2) / c.in_level).max(1)
        }
    };
    let known = cells(c.known).min(BAR);
    let both = (cells(c.known + c.learning).max(known + (c.learning > 0) as usize)).min(BAR);
    let x = text(buf, area, 14, y, &"█".repeat(known), theme::ok());
    let x = text(buf, area, x, y, &"▒".repeat(both - known), theme::accent());
    text(buf, area, x, y, &"·".repeat(BAR - both), theme::dim());
}
