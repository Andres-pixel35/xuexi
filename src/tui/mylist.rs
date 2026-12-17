//! The My list tab: every entry that is learning or known.

use std::collections::HashSet;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::input::TextInput;
use super::theme;
use super::widgets::{self, Columns, scroll_to, text};
use crate::dict::Dict;
use crate::entry::{Entry, Filter};
use crate::error::Result;
use crate::progress::{self, Status};
use crate::search;
use crate::setup::thousands;

/// Which statuses My list shows: learning, known.
pub type Shown = [bool; 2];

pub fn wanted(shown: Shown) -> Vec<Status> {
    let mut out = Vec::new();
    if shown[0] {
        out.push(Status::Learning);
    }
    if shown[1] {
        out.push(Status::Known);
    }
    out
}

pub struct MyList {
    pub input: TextInput,
    pub editing: bool,
    pub shown: Shown,
    rows: Vec<(Entry, Status)>,
    sel: usize,
    top: usize,
    /// Set when progress, the filter or the text may have changed.
    pub dirty: bool,
    /// Nothing at all is learning or known (checked only when no row shows).
    nothing_marked: bool,
    /// Rows the list showed at the last draw, for paging.
    page_h: usize,
}

impl MyList {
    pub fn new(shown: Shown) -> MyList {
        MyList {
            input: TextInput::default(),
            editing: false,
            shown,
            rows: Vec::new(),
            sel: 0,
            top: 0,
            dirty: true,
            nothing_marked: false,
            page_h: 10,
        }
    }

    fn refresh(&mut self, dict: &Dict, filter: &Filter) -> Result<()> {
        if !self.dirty {
            return Ok(());
        }
        self.dirty = false;
        // My list keeps its own statuses, so the filter's are left out.
        let filter = &filter.any_status();
        let mut rows = progress::my_list(dict, filter, &wanted(self.shown))?;
        let raw = self.input.text();
        if !crate::text::clean(&raw).is_empty() {
            let results = search::search(dict, &raw, filter)?;
            let ids: HashSet<i64> = results.groups.iter().flat_map(|g| g.hits.iter().copied()).collect();
            rows.retain(|(e, _)| ids.contains(&e.id));
        }
        self.nothing_marked = rows.is_empty()
            && progress::my_list(dict, &Filter::default(), &[Status::Learning, Status::Known])?.is_empty();
        self.rows = rows;
        self.sel = self.sel.min(self.rows.len().saturating_sub(1));
        Ok(())
    }

    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        if self.editing {
            vec![
                ("Enter", "open"),
                ("Up/Down", "move"),
                ("Ctrl-F", "filter"),
                ("Esc", "leave the box"),
            ]
        } else {
            vec![
                ("Enter", "open"),
                ("Up/Down j", "move"),
                ("/", "search"),
                ("f", "filter"),
                ("l k n", "set status"),
                ("y", "copy"),
            ]
        }
    }

    /// Handles a key on this tab. Returns an entry to open. Outside the box
    /// `k` means known, as on an open entry, so Up moves up.
    pub fn key(&mut self, dict: &Dict, filter: &Filter, key: KeyEvent) -> Result<Option<Entry>> {
        match key.code {
            KeyCode::Enter => return Ok(self.rows.get(self.sel).map(|(e, _)| e.clone())),
            KeyCode::Down => self.step(1),
            KeyCode::Up => self.step(-1),
            KeyCode::PageDown => self.step(self.page_h as isize),
            KeyCode::PageUp => self.step(-(self.page_h as isize)),
            KeyCode::Esc if self.editing => self.editing = false,
            _ if self.editing => {
                if self.input.handle(key) {
                    self.dirty = true;
                    self.sel = 0;
                }
            }
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => self.step(self.page_h as isize / 2),
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.step(-(self.page_h as isize / 2))
            }
            KeyCode::Char('j') => self.step(1),
            KeyCode::Home => self.step(isize::MIN / 2),
            KeyCode::End => self.step(isize::MAX / 2),
            KeyCode::Char(c @ ('l' | 'k' | 'n')) => {
                if let Some((e, _)) = self.rows.get(self.sel) {
                    let status = match c {
                        'l' => Status::Learning,
                        'k' => Status::Known,
                        _ => Status::New,
                    };
                    progress::set_status(dict, e, status, crate::time::now())?;
                    self.dirty = true;
                }
            }
            KeyCode::Esc if !self.input.is_empty() => {
                self.input.clear();
                self.dirty = true;
            }
            _ => {}
        }
        self.refresh(dict, filter)?;
        Ok(None)
    }

    /// The entry under the cursor, if the list shows one.
    pub fn selected(&self) -> Option<&Entry> {
        self.rows.get(self.sel).map(|(e, _)| e)
    }

    fn step(&mut self, d: isize) {
        let last = self.rows.len().saturating_sub(1) as isize;
        self.sel = (self.sel as isize).saturating_add(d).clamp(0, last) as usize;
    }

    /// Draws rows 2 to 21. Returns the cursor position while typing.
    pub fn draw(&mut self, buf: &mut Buffer, area: Rect, dict: &Dict, filter: &Filter) -> Result<Option<(u16, u16)>> {
        self.refresh(dict, filter)?;
        let cursor = widgets::search_line(buf, area, &self.input, self.editing, &filter.any_status().describe());
        let statuses = match self.shown {
            [true, true] => "learning and known",
            [true, false] => "learning",
            [false, true] => "known",
            [false, false] => "no status",
        };
        let kinds = match (filter.chars, filter.words) {
            (true, true) => "characters and words",
            (true, false) => "characters",
            (false, true) => "words",
            (false, false) => "nothing",
        };
        let y = area.top() + 3;
        let x = text(buf, area, 1, y, "Showing  ", theme::dim());
        let x = text(buf, area, x, y, statuses, theme::fg());
        text(buf, area, x, y, &format!(" · {kinds}"), theme::dim());
        widgets::hrule(buf, area, area.top() + 4);
        let list = Rect::new(
            area.left(),
            area.top() + 5,
            area.width - 1,
            area.height.saturating_sub(9),
        );
        if self.rows.is_empty() {
            let (a, b) = if !self.input.is_empty() {
                (
                    "Nothing in your list matches this search.",
                    "Esc leaves the box; Ctrl-U clears it.",
                )
            } else if self.nothing_marked {
                ("Your list is empty.", "Open an entry and press l to start learning it.")
            } else {
                ("Nothing in your list matches the filter.", "Press f to change it.")
            };
            text(buf, list, 3, list.top() + 1, a, theme::fg());
            text(buf, list, 3, list.top() + 3, b, theme::dim());
            return Ok(cursor);
        }
        let names = Rect::new(list.left(), list.top(), list.width, 1);
        let list = Rect::new(list.left(), list.top() + 1, list.width, list.height.saturating_sub(1));
        let h = list.height as usize;
        self.page_h = h;
        self.top = scroll_to(self.sel, self.top, h);
        let shown = &self.rows[self.top..self.rows.len().min(self.top + h)];
        let cols = Columns::fit(shown.iter().map(|(e, _)| e), list.width as usize, 16);
        widgets::column_names(buf, names, &cols, &[("Status", 12), ("HSK", 4)]);
        for (i, (e, status)) in shown.iter().enumerate() {
            let word = widgets::status_word(*status).to_lowercase();
            let tail = vec![
                (crate::text::pad(&word, 12), widgets::status_style(*status)),
                (widgets::level_cell(e), theme::dim()),
            ];
            widgets::entry_row(
                buf,
                list,
                list.top() + i as u16,
                e,
                &cols,
                &tail,
                self.top + i == self.sel,
            );
        }
        let last = self.top + shown.len();
        let count = format!(
            "{} to {} of {}",
            thousands(self.top + 1),
            thousands(last),
            thousands(self.rows.len())
        );
        text(buf, area, 1, list.bottom() + 1, &count, theme::dim());
        Ok(cursor)
    }
}
