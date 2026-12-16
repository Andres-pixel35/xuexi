//! The filter screen and where the filter is kept.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::mylist::{self, Shown};
use super::theme;
use super::widgets::{pieces, text, text_right};
use crate::dict::Dict;
use crate::entry::{self, Filter, level_name};
use crate::error::Result;
use crate::progress;
use crate::setup::thousands;

/// Settings keys in user.db.
const KEY_LEVELS: &str = "filter_levels";
const KEY_KINDS: &str = "filter_kinds";
const KEY_SHOWN: &str = "mylist_statuses";
const KEY_OUTSIDE: &str = "filter_outside_hsk";

/// The filter as last applied; the default when nothing was saved.
pub fn load(dict: &Dict) -> Filter {
    // Entries outside HSK (names, places, rare words) are hidden until asked for.
    let mut f = Filter {
        outside_hsk: progress::setting(dict, KEY_OUTSIDE).as_deref() == Some("on"),
        ..Filter::default()
    };
    if let Some(levels) = progress::setting(dict, KEY_LEVELS).and_then(|s| Filter::parse_levels(&s)) {
        f.levels = levels;
    }
    if let Some(kinds) = progress::setting(dict, KEY_KINDS) {
        f.chars = kinds.contains('c');
        f.words = kinds.contains('w');
    }
    f
}

pub fn load_shown(dict: &Dict) -> Shown {
    match progress::setting(dict, KEY_SHOWN) {
        Some(s) => [s.contains('l'), s.contains('k')],
        None => [true, true],
    }
}

pub fn save(dict: &Dict, f: &Filter, shown: Option<Shown>) -> Result<()> {
    let levels: Vec<String> = f.levels.iter().map(u8::to_string).collect();
    progress::set_setting(dict, KEY_LEVELS, &levels.join(","))?;
    let kinds = format!("{}{}", if f.chars { "c" } else { "" }, if f.words { "w" } else { "" });
    progress::set_setting(dict, KEY_KINDS, &kinds)?;
    progress::set_setting(dict, KEY_OUTSIDE, if f.outside_hsk { "on" } else { "off" })?;
    if let Some([l, k]) = shown {
        let s = format!("{}{}", if l { "l" } else { "" }, if k { "k" } else { "" });
        progress::set_setting(dict, KEY_SHOWN, &s)?;
    }
    Ok(())
}

pub enum Outcome {
    Stay,
    Cancel,
    /// The new filter, and the statuses when opened from My list. Saved.
    Apply(Filter, Option<Shown>),
}

/// Rows the cursor can be on: levels 1 to 7, characters, words, outside HSK, then
/// learning and known on My list.
const CHARS: usize = 7;
const WORDS: usize = 8;
const OUTSIDE: usize = 9;
const LEARNING: usize = 10;
const KNOWN: usize = 11;

pub struct FilterScreen {
    draft: Filter,
    shown: Option<Shown>,
    cursor: usize,
    counts: [usize; 7],
    matching: usize,
}

impl FilterScreen {
    /// `shown` is set when the filter is opened from My list.
    pub fn new(dict: &Dict, filter: &Filter, shown: Option<Shown>) -> Result<FilterScreen> {
        let mut s = FilterScreen {
            draft: filter.clone(),
            shown,
            cursor: 0,
            counts: [0; 7],
            matching: 0,
        };
        s.recount(dict, true)?;
        Ok(s)
    }

    fn recount(&mut self, dict: &Dict, levels_too: bool) -> Result<()> {
        if levels_too {
            for level in 1..=7u8 {
                let one = Filter {
                    levels: [level].into(),
                    ..self.draft.clone()
                };
                self.counts[level as usize - 1] = entry::count(dict, &one)?;
            }
        }
        self.matching = match self.shown {
            Some(shown) => progress::my_list(dict, &self.draft, &mylist::wanted(shown))?.len(),
            None => entry::count(dict, &self.draft)?,
        };
        Ok(())
    }

    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        vec![
            ("1-7", "level"),
            ("Space", "tick"),
            ("a", "all levels"),
            ("Enter", "apply"),
            ("Esc", "cancel"),
        ]
    }

    pub fn handle(&mut self, dict: &Dict, key: KeyEvent) -> Result<Outcome> {
        let rows = if self.shown.is_some() { KNOWN + 1 } else { OUTSIDE + 1 };
        match key.code {
            KeyCode::Esc => return Ok(Outcome::Cancel),
            KeyCode::Enter => {
                save(dict, &self.draft, self.shown)?;
                return Ok(Outcome::Apply(self.draft.clone(), self.shown));
            }
            KeyCode::Down | KeyCode::Char('j') => self.cursor = (self.cursor + 1).min(rows - 1),
            KeyCode::Up | KeyCode::Char('k') => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = rows - 1,
            KeyCode::Char(c @ '1'..='7') => {
                self.cursor = c as usize - '1' as usize;
                self.toggle(dict)?;
            }
            KeyCode::Char(' ') => self.toggle(dict)?,
            KeyCode::Char('a') => {
                self.draft.levels.clear();
                self.recount(dict, false)?;
            }
            _ => {}
        }
        Ok(Outcome::Stay)
    }

    fn toggle(&mut self, dict: &Dict) -> Result<()> {
        match self.cursor {
            i @ 0..=6 => {
                let level = i as u8 + 1;
                if !self.draft.levels.remove(&level) {
                    self.draft.levels.insert(level);
                }
            }
            CHARS => self.draft.chars = !self.draft.chars,
            WORDS => self.draft.words = !self.draft.words,
            OUTSIDE => self.draft.outside_hsk = !self.draft.outside_hsk,
            LEARNING | KNOWN => {
                if let Some(shown) = &mut self.shown {
                    shown[self.cursor - LEARNING] = !shown[self.cursor - LEARNING];
                }
            }
            _ => {}
        }
        self.recount(dict, matches!(self.cursor, CHARS | WORDS | OUTSIDE))
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect) {
        let tick = |on: bool| {
            if on {
                ("[x] ", theme::accent())
            } else {
                ("[ ] ", theme::dim())
            }
        };
        let label = |i: usize| {
            if i == self.cursor {
                theme::selected()
            } else {
                theme::fg()
            }
        };
        text(buf, area, 3, 3, "Filter", theme::bold());
        text(buf, area, 3, 5, "HSK level", theme::dim());
        text(buf, area, 34, 5, "Entries", theme::dim());
        for i in 0..7 {
            let y = 6 + i as u16;
            let level = i as u8 + 1;
            let (mark, style) = tick(self.draft.levels.contains(&level));
            pieces(
                buf,
                area,
                3,
                y,
                &[
                    (&format!("{level}  "), theme::dim()),
                    (mark, style),
                    (&level_name(level), label(i)),
                ],
            );
            text_right(buf, area, 41, y, &thousands(self.counts[i]), theme::fg());
        }
        let mut y = 14;
        text(buf, area, 3, y, "Show", theme::dim());
        let options: Vec<(usize, bool, &str)> = vec![
            (CHARS, self.draft.chars, "characters"),
            (WORDS, self.draft.words, "words"),
            (OUTSIDE, self.draft.outside_hsk, "outside HSK"),
        ];
        self.draw_options(buf, area, y, &options);
        if let Some(shown) = self.shown {
            y += 1;
            text(buf, area, 3, y, "Status", theme::dim());
            let options = vec![(LEARNING, shown[0], "learning"), (KNOWN, shown[1], "known")];
            self.draw_options(buf, area, y, &options);
        }
        let n = thousands(self.matching);
        let what = if self.matching == 1 {
            "entry matches"
        } else {
            "entries match"
        };
        text(buf, area, 3, y + 2, &format!("{n} {what}."), theme::fg());
        let notes = [
            "With no level ticked you see every level. Outside HSK adds the entries with no",
            "level (names, places, rare words); h switches it from any list.",
            "The filter stays on until you change it, and is shown on every list.",
        ];
        for (i, note) in notes.iter().enumerate() {
            text(buf, area, 3, y + 4 + i as u16, note, theme::dim());
        }
    }

    fn draw_options(&self, buf: &mut Buffer, area: Rect, y: u16, options: &[(usize, bool, &str)]) {
        let mut x = 12;
        for (row, on, name) in options {
            let (mark, style) = if *on {
                ("[x] ", theme::accent())
            } else {
                ("[ ] ", theme::dim())
            };
            let name_style = if *row == self.cursor {
                theme::selected()
            } else if *on {
                theme::accent()
            } else {
                theme::dim()
            };
            x = text(buf, area, x, y, mark, style);
            x = text(buf, area, x, y, name, name_style) + 3;
        }
    }
}
