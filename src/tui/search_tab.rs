//! The Search tab: the full list when the box is empty, grouped results
//! otherwise (the full list, results, a filtered list and no results).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::detail;
use super::input::TextInput;
use super::theme;
use super::widgets::{self, Columns, scroll_to, text};
use crate::dict::Dict;
use crate::entry::{self, Entry, Filter, level_short};
use crate::error::Result;
use crate::search;
use crate::setup::thousands;

/// Each result group shows this many; a line says how many more there are.
const GROUP_SHOWN: usize = 50;
/// Hidden matches listed when nothing else matched.
const HIDDEN_SHOWN: usize = 8;
/// Width of the preview pane right of the list, with its rule.
pub const PREVIEW: u16 = 36;

enum Row {
    Header(String),
    Entry(Entry),
    Note(String),
    /// A dim line at the left edge.
    Plain(String),
    Blank,
}

enum View {
    /// The box is empty: every entry the filter lets through, paged.
    Full,
    Results(Vec<Row>),
    /// Every match is hidden by the filter.
    Hidden(Vec<Entry>, usize),
    NoMatch(String),
}

pub struct SearchTab {
    pub input: TextInput,
    pub editing: bool,
    view: View,
    sel: usize,
    top: usize,
    /// Size of the full list.
    total: usize,
    /// A window of the full list: its offset and entries.
    page: (usize, Vec<Entry>),
    /// The text and filter the view was built for.
    built: Option<(String, Filter)>,
    /// Rows the list showed at the last draw, for paging.
    page_h: usize,
}

impl SearchTab {
    pub fn new() -> SearchTab {
        SearchTab {
            input: TextInput::default(),
            // The box is ready to type in from the start.
            editing: true,
            view: View::Full,
            sel: 0,
            top: 0,
            total: 0,
            page: (0, Vec::new()),
            built: None,
            page_h: 10,
        }
    }

    /// Rebuilds the view if the text or the filter changed.
    pub fn refresh(&mut self, dict: &Dict, filter: &Filter) -> Result<()> {
        let raw = self.input.text();
        if self.built.as_ref().is_some_and(|(t, f)| *t == raw && f == filter) {
            return Ok(());
        }
        self.built = Some((raw.clone(), filter.clone()));
        self.sel = 0;
        self.top = 0;
        self.page = (usize::MAX, Vec::new());
        if crate::text::clean(&raw).is_empty() {
            self.total = entry::count(dict, filter)?;
            self.view = View::Full;
            return Ok(());
        }
        let results = search::search(dict, &raw, filter)?;
        if results.visible() == 0 {
            self.view = if results.hidden() > 0 {
                let ids: Vec<i64> = results.groups.iter().flat_map(|g| g.hidden.iter().copied()).collect();
                let mut unique = Vec::new();
                for id in ids {
                    if !unique.contains(&id) {
                        unique.push(id);
                    }
                }
                let n = unique.len();
                unique.truncate(HIDDEN_SHOWN);
                View::Hidden(search::load(dict, &unique)?, n)
            } else {
                View::NoMatch(results.query)
            };
            return Ok(());
        }
        let mut rows = Vec::new();
        for g in results
            .groups
            .iter()
            .filter(|g| !g.hits.is_empty() || !g.hidden.is_empty())
        {
            if !rows.is_empty() {
                rows.push(Row::Blank);
            }
            if g.kind == search::GroupKind::WordsInText {
                rows.push(Row::Plain("No entry matches all of it.".into()));
            }
            rows.push(Row::Header(g.label.clone()));
            if g.kind == search::GroupKind::WordsInText {
                rows.push(Row::Blank);
            }
            let shown = &g.hits[..g.hits.len().min(GROUP_SHOWN)];
            rows.extend(search::load(dict, shown)?.into_iter().map(Row::Entry));
            if g.hits.len() > shown.len() {
                let more = thousands(g.hits.len() - shown.len());
                rows.push(Row::Note(format!("{more} more; type more to narrow")));
            }
            if !g.hidden.is_empty() {
                rows.push(Row::Note(format!(
                    "{} hidden by your filter",
                    thousands(g.hidden.len())
                )));
            }
        }
        self.sel = rows.iter().position(|r| matches!(r, Row::Entry(_))).unwrap_or(0);
        self.view = View::Results(rows);
        Ok(())
    }

    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        let empty = matches!(self.view, View::Hidden(..) | View::NoMatch(_));
        match (self.editing, empty) {
            (true, false) => vec![
                ("Enter", "open"),
                ("Up/Down", "move"),
                ("Ctrl-F", "filter"),
                ("Esc", "leave the box"),
            ],
            (true, true) => vec![("Ctrl-F", "filter"), ("Ctrl-U", "clear"), ("Esc", "leave the box")],
            (false, false) => vec![
                ("Enter", "open"),
                ("j k", "move"),
                ("/", "search"),
                ("f", "filter"),
                ("h", "outside HSK"),
                ("q", "quit"),
            ],
            (false, true) => vec![("/", "search"), ("Esc", "clear"), ("f", "filter"), ("q", "quit")],
        }
    }

    /// Handles a key on this tab. Returns an entry to open.
    pub fn key(&mut self, dict: &Dict, filter: &Filter, key: KeyEvent) -> Result<Option<Entry>> {
        match key.code {
            KeyCode::Enter => return self.selected(dict, filter),
            KeyCode::Down => self.step(1),
            KeyCode::Up => self.step(-1),
            KeyCode::PageDown => self.step(self.page_h as isize),
            KeyCode::PageUp => self.step(-(self.page_h as isize)),
            KeyCode::Esc if self.editing => self.editing = false,
            _ if self.editing => {
                if self.input.handle(key) {
                    self.refresh(dict, filter)?;
                }
            }
            KeyCode::Char('d') if ctrl(key) => self.step(self.page_h as isize / 2),
            KeyCode::Char('u') if ctrl(key) => self.step(-(self.page_h as isize / 2)),
            KeyCode::Char('j') => self.step(1),
            KeyCode::Char('k') => self.step(-1),
            KeyCode::Home => self.step(isize::MIN / 2),
            KeyCode::End => self.step(isize::MAX / 2),
            KeyCode::Esc => {
                self.input.clear();
                self.refresh(dict, filter)?;
            }
            _ => {}
        }
        Ok(None)
    }

    /// Replaces the text, as when 汉字 is typed or pasted outside the box.
    pub fn start(&mut self, dict: &Dict, filter: &Filter, text: &str) -> Result<()> {
        self.input.set(text);
        self.editing = true;
        self.refresh(dict, filter)
    }

    fn step(&mut self, d: isize) {
        match &self.view {
            View::Full => {
                let last = self.total.saturating_sub(1) as isize;
                self.sel = (self.sel as isize).saturating_add(d).clamp(0, last) as usize;
            }
            View::Results(rows) => {
                let entries: Vec<usize> = rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| matches!(r, Row::Entry(_)))
                    .map(|(i, _)| i)
                    .collect();
                let Some(at) = entries.iter().position(|&i| i == self.sel) else {
                    return;
                };
                let to = (at as isize).saturating_add(d).clamp(0, entries.len() as isize - 1);
                self.sel = entries[to as usize];
            }
            _ => {}
        }
    }

    fn selected(&mut self, dict: &Dict, filter: &Filter) -> Result<Option<Entry>> {
        Ok(match &self.view {
            View::Full => entry::list(dict, filter, self.sel, 1)?.into_iter().next(),
            View::Results(rows) => match rows.get(self.sel) {
                Some(Row::Entry(e)) => Some(e.clone()),
                _ => None,
            },
            _ => None,
        })
    }

    /// Draws rows 2 to 21. Returns the cursor position while typing.
    pub fn draw(&mut self, buf: &mut Buffer, area: Rect, dict: &Dict, filter: &Filter) -> Result<Option<(u16, u16)>> {
        self.refresh(dict, filter)?;
        let cursor = widgets::search_line(buf, area, &self.input, self.editing, &filter.describe());
        widgets::hrule(buf, area, area.top() + 3);
        let list_w = area.width - PREVIEW;
        let list = Rect::new(area.left(), area.top() + 4, list_w, area.height.saturating_sub(6));
        let preview = Rect::new(list_w + 2, area.top() + 4, PREVIEW - 4, area.height.saturating_sub(8));
        let selected = match &mut self.view {
            View::Full => {
                widgets::vrule(buf, list_w, list.top(), list.bottom());
                None
            }
            View::Results(rows) => {
                widgets::vrule(buf, list_w, list.top(), list.bottom());
                self.page_h = list.height.saturating_sub(2) as usize;
                self.top = scroll_to(self.sel, self.top, self.page_h);
                // The group heading stays visible above the first match.
                if self.top > 0 && rows[..self.sel].iter().all(|r| !matches!(r, Row::Entry(_))) {
                    self.top = 0;
                }
                draw_results(buf, list, rows, self.sel, self.top);
                match rows.get(self.sel) {
                    Some(Row::Entry(e)) => Some(e.clone()),
                    _ => None,
                }
            }
            View::Hidden(entries, n) => {
                draw_hidden(buf, area, entries, *n, filter);
                None
            }
            View::NoMatch(q) => {
                draw_no_match(buf, area, q);
                None
            }
        };
        let selected = match self.view {
            View::Full => draw_full(self, buf, list, dict, filter)?,
            _ => selected,
        };
        if let Some(e) = selected {
            detail::draw_preview(buf, preview, dict, &e)?;
        }
        Ok(cursor)
    }
}

/// True when Ctrl is held.
fn ctrl(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
}

/// The full list: title, column names, rows and a count. Returns the selected entry.
fn draw_full(tab: &mut SearchTab, buf: &mut Buffer, list: Rect, dict: &Dict, filter: &Filter) -> Result<Option<Entry>> {
    text(buf, list, 1, list.top(), "All entries", theme::accent_bold());
    let rows = Rect::new(list.left(), list.top() + 2, list.width, list.height.saturating_sub(4));
    let h = rows.height as usize;
    tab.page_h = h;
    if tab.total == 0 {
        text(
            buf,
            list,
            3,
            list.top() + 2,
            "Nothing matches the filter.",
            theme::dim(),
        );
        text(buf, list, 3, list.top() + 4, "Press f to change it.", theme::dim());
        return Ok(None);
    }
    tab.sel = tab.sel.min(tab.total - 1);
    tab.top = scroll_to(tab.sel, tab.top, h);
    if tab.page.0 != tab.top || tab.page.1.len() < h.min(tab.total - tab.top) {
        tab.page = (tab.top, entry::list(dict, filter, tab.top, h)?);
    }
    let entries = &tab.page.1;
    let cols = Columns::fit(entries.iter(), (rows.width - 1) as usize, 4);
    let names = Rect::new(rows.left(), list.top() + 1, rows.width - 1, 1);
    widgets::column_names(buf, names, &cols, &[("HSK", 4)]);
    for (i, e) in entries.iter().enumerate() {
        let tail = vec![(widgets::level_cell(e), theme::dim())];
        let row_area = Rect::new(rows.left(), rows.top(), rows.width - 1, rows.height);
        widgets::entry_row(
            buf,
            row_area,
            rows.top() + i as u16,
            e,
            &cols,
            &tail,
            tab.top + i == tab.sel,
        );
    }
    let last = (tab.top + entries.len()).min(tab.total);
    let count = format!(
        "{} to {} of {}",
        thousands(tab.top + 1),
        thousands(last),
        thousands(tab.total)
    );
    text(buf, list, 1, list.bottom() - 1, &count, theme::dim());
    Ok(entries.get(tab.sel - tab.top).cloned())
}

/// The results: title, column names, then the groups from row `top`.
fn draw_results(buf: &mut Buffer, area: Rect, rows: &[Row], sel: usize, top: usize) {
    text(buf, area, 1, area.top(), "Search results", theme::accent_bold());
    let list = Rect::new(area.left(), area.top() + 2, area.width, area.height.saturating_sub(2));
    let shown = &rows[top..rows.len().min(top + list.height as usize)];
    let cols = Columns::fit(
        shown
            .iter()
            .filter_map(|r| if let Row::Entry(e) = r { Some(e) } else { None }),
        (list.width - 1) as usize,
        4,
    );
    let row_area = Rect::new(list.left(), list.top(), list.width - 1, list.height);
    let names = Rect::new(list.left(), area.top() + 1, list.width - 1, 1);
    widgets::column_names(buf, names, &cols, &[("HSK", 4)]);
    for (i, row) in shown.iter().enumerate() {
        let y = list.top() + i as u16;
        match row {
            Row::Header(s) => {
                text(buf, row_area, 1, y, s, theme::accent_bold());
            }
            Row::Note(s) => {
                text(buf, row_area, 3, y, s, theme::dim());
            }
            Row::Plain(s) => {
                text(buf, row_area, 1, y, s, theme::dim());
            }
            Row::Entry(e) => {
                let tail = vec![(widgets::level_cell(e), theme::dim())];
                widgets::entry_row(buf, row_area, y, e, &cols, &tail, top + i == sel);
            }
            Row::Blank => {}
        }
    }
}

/// Every match is hidden by the filter.
fn draw_hidden(buf: &mut Buffer, area: Rect, entries: &[Entry], n: usize, filter: &Filter) {
    let y = area.top() + 6;
    let outside = filter.levels.is_empty() && !filter.outside_hsk;
    let scope = if outside {
        "in HSK".to_string()
    } else if !filter.levels.is_empty() {
        format!(
            "in HSK {}",
            filter
                .levels
                .iter()
                .map(|l| level_short(*l))
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else if filter.chars {
        "among characters".into()
    } else {
        "among words".into()
    };
    text(buf, area, 3, y, &format!("No match {scope}."), theme::fg());
    let what = if n == 1 {
        "1 match is".to_string()
    } else {
        format!("{} matches are", thousands(n))
    };
    text(
        buf,
        area,
        3,
        y + 2,
        &format!("{what} hidden by your filter:"),
        theme::fg(),
    );
    let cols = Columns::fit(entries.iter(), 60, 8);
    let rows = Rect::new(area.left() + 3, area.top(), 70, area.height);
    for (i, e) in entries.iter().enumerate() {
        let level = e.hsk.map(entry::level_name).unwrap_or_else(|| "not in HSK".into());
        widgets::entry_row(buf, rows, y + 4 + i as u16, e, &cols, &[(level, theme::dim())], false);
    }
    let mut next = y + 5 + entries.len() as u16;
    if n > entries.len() {
        text(
            buf,
            area,
            5,
            next - 1,
            &format!("and {} more", thousands(n - entries.len())),
            theme::dim(),
        );
        next += 1;
    }
    let hint = if outside && entries.iter().any(|e| e.hsk.is_none()) {
        "Press Esc then h to show the entries outside HSK."
    } else {
        "Press Ctrl-F to change the filter."
    };
    text(buf, area, 3, next, hint, theme::fg());
}

/// Nothing matches the query.
fn draw_no_match(buf: &mut Buffer, area: Rect, query: &str) {
    let y = area.top() + 6;
    text(buf, area, 3, y, &format!("No match for “{query}”."), theme::fg());
    text(buf, area, 3, y + 2, "Try one of these:", theme::fg());
    let tips = [
        ("a tone number", "ma3"),
        ("pinyin, no tone", "ma"),
        ("an English word", "horse"),
        ("a character", "马"),
    ];
    for (i, (what, example)) in tips.iter().enumerate() {
        let x = text(
            buf,
            area,
            5,
            y + 3 + i as u16,
            &crate::text::pad(what, 20),
            theme::dim(),
        );
        text(buf, area, x, y + 3 + i as u16, example, theme::fg());
    }
}
