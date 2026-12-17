//! The entry screen (characters, words, and characters without stroke data) and the preview pane
//! beside lists.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::player::Player;
use super::theme;
use super::widgets::{self, Columns, Styled, draw_lines, pieces, text, text_right, wrap};
use crate::dict::Dict;
use crate::entry::{self, Details, Entry, Sentence};
use crate::error::Result;
use crate::pinyin;
use crate::progress::{self, Status};

/// Meanings grouped as the preview shows them: for a character every
/// reading hanzidict knows, for a word its type and definitions.
pub fn meaning_lines(dict: &Dict, e: &Entry, w: usize) -> Result<Vec<Styled>> {
    let mut lines: Vec<Styled> = Vec::new();
    if e.is_char {
        let senses = entry::senses(dict, &e.simp, None)?;
        let mut groups: Vec<(String, String, Vec<String>)> = Vec::new();
        for (reading, pos, en, main) in senses.into_iter().filter(|s| s.3) {
            let _ = main;
            match groups.iter_mut().find(|(r, p, _)| *r == reading && *p == pos) {
                Some((_, _, list)) => list.push(en),
                None => groups.push((reading, pos, vec![en])),
            }
        }
        // The entry's own reading first.
        groups.sort_by_key(|(r, _, _)| *r != e.pinyin);
        let mut last_reading = String::new();
        for (reading, pos, list) in groups {
            if !lines.is_empty() {
                lines.push(Vec::new());
            }
            let shown = if reading == last_reading {
                String::new()
            } else {
                pinyin::display(&reading)
            };
            let pad = " ".repeat(crate::text::width(&pinyin::display(&reading)) + 2);
            let head = if shown.is_empty() { pad } else { format!("{shown}  ") };
            lines.push(vec![(head, theme::fg()), (pos, theme::dim())]);
            for l in wrap(&list.join("; "), w.saturating_sub(2)) {
                lines.push(vec![(format!("  {l}"), theme::fg())]);
            }
            last_reading = reading;
        }
        if !lines.is_empty() {
            return Ok(lines);
        }
    }
    let d = entry::details(dict, e)?;
    if let Some(t) = &d.word_type {
        lines.push(vec![(t.clone(), theme::dim())]);
    }
    for def in &d.defs {
        for l in wrap(def, w.saturating_sub(2)) {
            lines.push(vec![(format!("  {l}"), theme::fg())]);
        }
    }
    if d.defs.is_empty() {
        lines.push(vec![("  (no definition in CC-CEDICT)".into(), theme::dim())]);
    }
    Ok(lines)
}

/// The preview pane beside a list.
pub fn draw_preview(buf: &mut Buffer, area: Rect, dict: &Dict, e: &Entry) -> Result<()> {
    let x = area.left();
    let w = area.width as usize;
    let mut head = text(buf, area, x, area.top(), &e.simp, theme::bold());
    head = text(buf, area, head + 2, area.top(), &e.display, theme::bold());
    let _ = head;
    text_right(
        buf,
        area,
        area.right() - 1,
        area.top(),
        &widgets::level(e),
        theme::dim(),
    );
    // Radical, strokes and status sit at the bottom; meanings fill the rest.
    let status = progress::status_of(dict, e)?;
    let bottom = area.bottom() - 1;
    let mut info: Vec<Vec<(String, ratatui::style::Style)>> = Vec::new();
    if e.is_char
        && let Some((radical, strokes)) = entry::char_info(dict, &e.simp)?
    {
        if let Some(r) = radical {
            info.push(vec![("Radical ".into(), theme::dim()), (r, theme::dim())]);
        }
        if let Some(n) = strokes {
            info.push(vec![(format!("Strokes {n}"), theme::dim())]);
        }
        info.push(Vec::new());
    }
    info.push(vec![
        ("Status  ".into(), theme::dim()),
        (widgets::status_word(status).into(), widgets::status_style(status)),
    ]);
    let info_top = bottom + 1 - info.len() as u16;
    for (i, l) in info.iter().enumerate() {
        let parts: Vec<(&str, _)> = l.iter().map(|(s, st)| (s.as_str(), *st)).collect();
        pieces(buf, area, x, info_top + i as u16, &parts);
    }
    let big_h = draw_big(
        buf,
        Rect::new(x, area.top() + 2, area.width, area.height / 3),
        dict,
        &e.simp,
    )?;
    let top = area.top() + 2 + if big_h > 0 { big_h + 1 } else { 0 };
    let body = Rect::new(x, top, area.width, info_top.saturating_sub(top + 1));
    let mut lines = meaning_lines(dict, e, w)?;
    if lines.len() > body.height as usize {
        lines.truncate(body.height as usize);
        if let Some(last) = lines.last_mut() {
            *last = vec![("  …".into(), theme::dim())];
        }
    }
    draw_lines(buf, body, &lines, 0);
    Ok(())
}

/// The tallest big characters, in rows.
const BIG_MAX: usize = 12;
/// The smallest that still reads, in rows (12 cells wide). On an 80×24 screen the panel is
/// too short for it, and the meanings keep the room.
const BIG_MIN: usize = 6;

/// How big the characters of a `count`-character word can be drawn in `width`×`height` cells:
/// their size in rows and how many fit on a line. The biggest that fits wins; a long word
/// wraps onto more lines; `None` when even the smallest does not fit.
fn big_layout(count: usize, width: usize, height: usize) -> Option<(usize, usize)> {
    (BIG_MIN..=BIG_MAX.min(height)).rev().find_map(|rows| {
        let per_line = width / (rows * 2);
        (per_line > 0 && count.div_ceil(per_line) * rows <= height).then_some((rows, per_line))
    })
}

/// Pictures by character and size, or `None` for a character without stroke data.
type Glyphs = std::collections::HashMap<(char, usize), Option<Vec<String>>>;

thread_local! {
    /// Pictures drawn lately: the list redraws the preview often.
    static GLYPHS: std::cell::RefCell<Glyphs> = Default::default();
}

fn glyph(dict: &Dict, ch: char, rows: usize) -> Result<Option<Vec<String>>> {
    if let Some(g) = GLYPHS.with_borrow(|m| m.get(&(ch, rows)).cloned()) {
        return Ok(g);
    }
    let g = crate::strokes::glyph(dict, ch, rows)?;
    GLYPHS.with_borrow_mut(|m| {
        if m.len() > 64 {
            m.clear();
        }
        m.insert((ch, rows), g.clone());
    });
    Ok(g)
}

/// The characters of `simp` drawn large from their stroke data, centred in `area`. Returns the
/// rows used: none when a character has no stroke data or the word does not fit.
fn draw_big(buf: &mut Buffer, area: Rect, dict: &Dict, simp: &str) -> Result<u16> {
    let chars: Vec<char> = simp.chars().collect();
    let Some((rows, per_line)) = big_layout(chars.len(), area.width as usize, area.height as usize) else {
        return Ok(0);
    };
    let mut pictures = Vec::new();
    for &c in &chars {
        match glyph(dict, c, rows)? {
            Some(g) => pictures.push(g),
            None => return Ok(0),
        }
    }
    for (line, group) in pictures.chunks(per_line).enumerate() {
        let w = (group.len() * rows * 2) as u16;
        let x0 = area.left() + (area.width - w) / 2;
        for (i, g) in group.iter().enumerate() {
            let x = x0 + (i * rows * 2) as u16;
            for (r, cells) in g.iter().enumerate() {
                text(buf, area, x, area.top() + (line * rows + r) as u16, cells, theme::fg());
            }
        }
    }
    Ok((pictures.len().div_ceil(per_line) * rows) as u16)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Meanings,
    Words,
    Sentences,
}

/// What a key did on the entry screen.
pub enum Outcome {
    Stay,
    Back,
    Open(Entry),
}

pub struct Detail {
    pub entry: Entry,
    details: Details,
    pub tab: Tab,
    scroll: usize,
    words: Option<Vec<Entry>>,
    word_sel: usize,
    /// Rows the tab's body showed at the last draw (words count as one each), for paging.
    page_h: usize,
    sentences: Option<Vec<Sentence>>,
    more: bool,
    /// Pinyin under example sentences (`p`; saved as a setting).
    sentence_pinyin: bool,
    /// Lines of the current tab, rebuilt when the tab, width or a toggle changes.
    lines_cache: Option<(Tab, u16, bool, Vec<Styled>)>,
    message: Option<String>,
    /// The stroke drawing, when Make Me a Hanzi has every character.
    pub player: Option<Player>,
}

const WORDS_LIMIT: usize = 200;
const PINYIN_SETTING: &str = "sentence_pinyin";
const SENTENCES_LIMIT: usize = 100;

impl Detail {
    pub fn new(dict: &Dict, entry: Entry) -> Result<Detail> {
        let details = entry::details(dict, &entry)?;
        let player = Player::new(dict, &entry.simp)?;
        Ok(Detail {
            entry,
            details,
            tab: Tab::Meanings,
            scroll: 0,
            words: None,
            word_sel: 0,
            page_h: 10,
            sentences: None,
            more: false,
            sentence_pinyin: progress::setting(dict, PINYIN_SETTING).is_none_or(|v| v != "off"),
            lines_cache: None,
            message: None,
            player,
        })
    }

    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        if let Some(p) = self.player.as_ref().filter(|p| p.started()) {
            return p.keys();
        }
        let mut keys = vec![("←→ m w e", "tabs"), ("l k n", "status")];
        if let Some(p) = &self.player {
            keys.insert(0, ("a", "animate"));
            if p.char_count() > 1 {
                keys.insert(1, ("Tab", "char"));
            }
        }
        if self.tab == Tab::Words {
            keys.push(("Enter", "open"));
        } else if self.tab == Tab::Sentences {
            keys.push((
                "p",
                if self.sentence_pinyin {
                    "hide pinyin"
                } else {
                    "show pinyin"
                },
            ));
        } else if self.tab == Tab::Meanings && !self.details.more_senses.is_empty() {
            keys.push(("+", if self.more { "fewer" } else { "more" }));
        } else {
            keys.push(("↑↓", "scroll"));
        }
        keys.push(("y", "copy"));
        keys.push(("Esc", "back"));
        keys
    }

    /// What `y` copies: the selected word on the Words tab, else this entry.
    pub fn copy_text(&self) -> &str {
        match self.words.as_ref().and_then(|w| w.get(self.word_sel)) {
            Some(word) if self.tab == Tab::Words => &word.simp,
            _ => &self.entry.simp,
        }
    }

    pub fn handle(&mut self, dict: &Dict, key: KeyEvent, now: i64) -> Result<Outcome> {
        self.message = None;
        if let Some(p) = &mut self.player {
            match key.code {
                KeyCode::Char('a') => {
                    p.start();
                    return Ok(Outcome::Stay);
                }
                KeyCode::Esc if p.started() => {
                    p.stop();
                    return Ok(Outcome::Stay);
                }
                KeyCode::Tab | KeyCode::BackTab if p.char_count() > 1 => {
                    p.step_char(key.code == KeyCode::Tab);
                    return Ok(Outcome::Stay);
                }
                code if p.started() && p.key(code) => return Ok(Outcome::Stay),
                _ => {}
            }
        }
        match key.code {
            KeyCode::Esc => return Ok(Outcome::Back),
            KeyCode::Char('m') => self.set_tab(Tab::Meanings),
            KeyCode::Char('w') => self.set_tab(Tab::Words),
            KeyCode::Char('e') => self.set_tab(Tab::Sentences),
            KeyCode::Left => self.set_tab(match self.tab {
                Tab::Meanings => Tab::Sentences,
                Tab::Words => Tab::Meanings,
                Tab::Sentences => Tab::Words,
            }),
            KeyCode::Right => self.set_tab(match self.tab {
                Tab::Meanings => Tab::Words,
                Tab::Words => Tab::Sentences,
                Tab::Sentences => Tab::Meanings,
            }),
            KeyCode::Char('+') => {
                self.more = !self.more;
                self.lines_cache = None;
            }
            KeyCode::Char('p') if self.tab == Tab::Sentences => {
                self.sentence_pinyin = !self.sentence_pinyin;
                self.lines_cache = None;
                progress::set_setting(dict, PINYIN_SETTING, if self.sentence_pinyin { "on" } else { "off" })?;
            }
            KeyCode::Char(c @ ('l' | 'k' | 'n')) => {
                let status = match c {
                    'l' => Status::Learning,
                    'k' => Status::Known,
                    _ => Status::New,
                };
                progress::set_status(dict, &self.entry, status, now)?;
            }
            KeyCode::Up => self.move_by(-1),
            KeyCode::Down => self.move_by(1),
            KeyCode::PageUp => self.move_by(-(self.page_h as isize)),
            KeyCode::PageDown => self.move_by(self.page_h as isize),
            KeyCode::Home => self.move_by(isize::MIN / 2),
            KeyCode::End => self.move_by(isize::MAX / 2),
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.move_by(self.page_h as isize / 2)
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.move_by(-(self.page_h as isize / 2))
            }
            KeyCode::Enter if self.tab == Tab::Words => {
                if let Some(e) = self.words.as_ref().and_then(|w| w.get(self.word_sel)) {
                    return Ok(Outcome::Open(e.clone()));
                }
            }
            _ => {}
        }
        Ok(Outcome::Stay)
    }

    fn set_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.scroll = 0;
            self.lines_cache = None;
        }
    }

    fn move_by(&mut self, d: isize) {
        if self.tab == Tab::Words {
            let n = self.words.as_ref().map_or(0, Vec::len);
            self.word_sel = (self.word_sel as isize + d).clamp(0, n.saturating_sub(1) as isize) as usize;
        } else {
            self.scroll = (self.scroll as isize + d).max(0) as usize;
        }
    }

    /// The facts under the heading: traditional form, radical and strokes,
    /// word type, measure words.
    fn facts(&self) -> Vec<Styled> {
        let e = &self.entry;
        let d = &self.details;
        let mut out: Vec<Styled> = Vec::new();
        if e.trad != e.simp {
            out.push(vec![
                ("Traditional ".into(), theme::dim()),
                (e.trad.clone(), theme::fg()),
            ]);
        }
        if e.is_char && (d.radical.is_some() || d.strokes.is_some()) {
            let mut l: Styled = Vec::new();
            if let Some(r) = &d.radical {
                l.push(("Radical ".into(), theme::dim()));
                l.push((r.clone(), theme::fg()));
                l.push(("   ".into(), theme::dim()));
            }
            if let Some(n) = d.strokes {
                l.push(("Strokes ".into(), theme::dim()));
                l.push((n.to_string(), theme::fg()));
            }
            out.push(l);
        }
        if let Some(t) = d.word_type.as_ref().filter(|_| !e.is_char || d.senses.is_empty()) {
            out.push(vec![("Word type ".into(), theme::dim()), (t.clone(), theme::fg())]);
        }
        if !d.measure.is_empty() {
            let mut l: Styled = vec![("Measure word ".into(), theme::dim())];
            for (i, m) in d.measure.iter().enumerate() {
                if i > 0 {
                    l.push(("  ".into(), theme::fg()));
                }
                l.push((m.clone(), theme::fg()));
            }
            out.push(l);
        }
        out
    }

    fn tab_lines(&mut self, dict: &Dict, w: u16) -> Result<Vec<Styled>> {
        if let Some((tab, cw, more, lines)) = &self.lines_cache
            && *tab == self.tab
            && *cw == w
            && *more == self.more
        {
            return Ok(lines.clone());
        }
        let w_us = w as usize;
        let lines = match self.tab {
            Tab::Meanings => self.meanings(w_us),
            Tab::Words => {
                if self.words.is_none() {
                    self.words = Some(entry::words_containing(dict, &self.entry.simp, WORDS_LIMIT)?);
                }
                Vec::new() // drawn as a selectable list
            }
            Tab::Sentences => {
                if self.sentences.is_none() {
                    self.sentences = Some(entry::sentences(dict, &self.entry.simp, SENTENCES_LIMIT)?);
                }
                self.sentence_lines(w_us)
            }
        };
        self.lines_cache = Some((self.tab, w, self.more, lines.clone()));
        Ok(lines)
    }

    fn meanings(&self, w: usize) -> Vec<Styled> {
        let d = &self.details;
        let mut lines: Vec<Styled> = Vec::new();
        let group = |lines: &mut Vec<Styled>, groups: &[(String, Vec<String>)]| {
            for (pos, list) in groups {
                if !lines.is_empty() {
                    lines.push(Vec::new());
                }
                lines.push(vec![(
                    if pos.is_empty() { "meaning".into() } else { pos.clone() },
                    theme::accent(),
                )]);
                for s in list {
                    for l in wrap(s, w.saturating_sub(2)) {
                        lines.push(vec![(format!("  {l}"), theme::fg())]);
                    }
                }
            }
        };
        if !d.senses.is_empty() {
            group(&mut lines, &d.senses);
        } else {
            if let Some(t) = &d.word_type {
                lines.push(vec![(t.clone(), theme::accent())]);
            }
            for def in &d.defs {
                for l in wrap(def, w.saturating_sub(2)) {
                    lines.push(vec![(format!("  {l}"), theme::fg())]);
                }
            }
            if d.defs.is_empty() {
                lines.push(vec![("No definition in CC-CEDICT.".into(), theme::dim())]);
            }
        }
        if !d.more_senses.is_empty() {
            lines.push(Vec::new());
            if self.more {
                lines.push(vec![("More meanings (汉典, some archaic)".into(), theme::dim())]);
                group(&mut lines, &d.more_senses);
            } else {
                let n: usize = d.more_senses.iter().map(|(_, l)| l.len()).sum();
                lines.push(vec![(format!("+ {n} more from 汉典, some archaic"), theme::dim())]);
            }
        }
        lines
    }

    fn sentence_lines(&self, w: usize) -> Vec<Styled> {
        let mut lines: Vec<Styled> = Vec::new();
        let list = self.sentences.as_deref().unwrap_or_default();
        if list.is_empty() {
            lines.push(vec![("No example sentences for this one.".into(), theme::dim())]);
            return lines;
        }
        for s in list {
            for l in wrap(&s.zh, w) {
                lines.push(vec![(l, theme::fg())]);
            }
            if self.sentence_pinyin && !s.pinyin.is_empty() {
                for l in wrap(&s.pinyin, w) {
                    lines.push(vec![(l, theme::accent())]);
                }
            }
            // Several translations each start with "· ", so a wrapped one is not taken for two.
            let many = s.en.lines().count() > 1;
            let mut en: Vec<String> = Vec::new();
            for t in s.en.lines() {
                for (i, l) in wrap(t, w.saturating_sub(if many { 2 } else { 0 }))
                    .into_iter()
                    .enumerate()
                {
                    en.push(match (many, i) {
                        (false, _) => l,
                        (true, 0) => format!("· {l}"),
                        (true, _) => format!("  {l}"),
                    });
                }
            }
            let author_w = crate::text::width(&s.author);
            let last_w = en.last().map_or(0, |l| crate::text::width(l));
            for l in en {
                lines.push(vec![(l, theme::fg())]);
            }
            // The author goes after the last line when it fits there, else on a line of its own.
            if last_w + 2 + author_w <= w
                && let Some(last) = lines.last_mut()
            {
                last.push((" ".repeat(w - last_w - author_w), theme::fg()));
                last.push((s.author.clone(), theme::dim()));
            } else {
                let pad = w.saturating_sub(author_w);
                lines.push(vec![(" ".repeat(pad), theme::fg()), (s.author.clone(), theme::dim())]);
            }
            lines.push(Vec::new());
        }
        lines
    }

    pub fn draw(&mut self, buf: &mut Buffer, area: Rect, dict: &Dict) -> Result<()> {
        // Left: the stroke drawing (32 columns); right: everything else.
        let right = Rect::new(
            area.left() + 35,
            area.top() + 1,
            area.width.saturating_sub(37),
            area.height.saturating_sub(2),
        );
        widgets::vrule(buf, area.left() + 33, area.top(), area.bottom());
        let e = self.entry.clone();
        let mut x = text(buf, right, right.left(), right.top(), &e.simp, theme::bold());
        x = text(buf, right, x + 2, right.top(), &e.display, theme::bold());
        let _ = x;
        text_right(
            buf,
            right,
            right.right(),
            right.top(),
            &widgets::level(&e),
            theme::dim(),
        );
        let mut y = right.top() + 2;
        for l in self.facts() {
            let parts: Vec<(&str, _)> = l.iter().map(|(s, st)| (s.as_str(), *st)).collect();
            pieces(buf, right, right.left(), y, &parts);
            y += 1;
        }
        let status = progress::status_of(dict, &e)?;
        pieces(
            buf,
            right,
            right.left(),
            y,
            &[
                ("Status ", theme::dim()),
                (widgets::status_word(status), widgets::status_style(status)),
            ],
        );
        y += 2;
        // Tabs, with a rule under them.
        let mut tx = right.left() + 1;
        for (tab, label) in [
            (Tab::Meanings, " Meanings "),
            (Tab::Words, " Words "),
            (Tab::Sentences, " Sentences "),
        ] {
            let style = if tab == self.tab {
                theme::selected()
            } else {
                theme::dim()
            };
            tx = text(buf, right, tx, y, label, style) + 1;
        }
        let rule_area = Rect::new(right.left(), y + 1, right.width + 2, 1);
        widgets::hrule(buf, rule_area, y + 1);
        let body = Rect::new(right.left(), y + 2, right.width, right.bottom().saturating_sub(y + 2));
        if self.tab == Tab::Words {
            self.tab_lines(dict, body.width)?;
            self.draw_words(buf, body);
        } else {
            let lines = self.tab_lines(dict, body.width)?;
            let mut body = body;
            if self.tab == Tab::Sentences && !self.sentences.as_deref().unwrap_or_default().is_empty() {
                text(
                    buf,
                    area,
                    body.left(),
                    area.bottom() - 1,
                    "Sentences: tatoeba.org, CC BY 2.0 FR",
                    theme::dim(),
                );
                body.height = body.height.saturating_sub(1);
            }
            self.page_h = body.height as usize;
            let max_scroll = lines.len().saturating_sub(body.height as usize);
            self.scroll = self.scroll.min(max_scroll);
            draw_lines(buf, body, &lines, self.scroll);
        }
        if let Some(m) = &self.message {
            text(buf, area, area.left() + 2, area.bottom() - 1, m, theme::dim());
        }
        Ok(())
    }

    fn draw_words(&mut self, buf: &mut Buffer, body: Rect) {
        let words = self.words.as_deref().unwrap_or_default();
        if words.is_empty() {
            text(
                buf,
                body,
                body.left(),
                body.top(),
                "No words contain this one.",
                theme::dim(),
            );
            return;
        }
        // Rows are spaced one apart.
        let visible = (body.height as usize).div_ceil(2);
        self.page_h = visible;
        let top = self.word_sel.saturating_sub(visible.saturating_sub(1));
        let cols = Columns::fit(words.iter().skip(top).take(visible), body.width as usize + 1, 7);
        let row_area = Rect::new(body.left().saturating_sub(2), body.top(), body.width + 2, body.height);
        for (i, e) in words.iter().enumerate().skip(top).take(visible) {
            let y = body.top() + ((i - top) * 2) as u16;
            let level = widgets::level(e);
            let tail = vec![(format!("{level:>7}"), theme::dim())];
            widgets::entry_row(buf, row_area, y, e, &cols, &tail, i == self.word_sel);
        }
    }

    /// The left pane: the stroke drawing, or a note when there is no data.
    pub fn draw_left(&self, buf: &mut Buffer, area: Rect) {
        let left = Rect::new(area.left(), area.top(), 33, area.height);
        if let Some(p) = &self.player {
            p.draw(buf, left);
        } else {
            // A character without stroke data shows at normal size with a note.
            let w = crate::text::width(&self.entry.simp) as u16;
            let x = left.left() + (33u16.saturating_sub(w)) / 2;
            text(buf, left, x, left.top() + 6, &self.entry.simp, theme::bold());
            text(
                buf,
                left,
                left.left() + 4,
                left.top() + 9,
                "No stroke data for this one",
                theme::dim(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_characters_fit_the_panel() {
        // A 32-cell panel: one character as big as the height allows (12 rows at most).
        assert_eq!(big_layout(1, 32, 12), Some((12, 1)));
        assert_eq!(big_layout(1, 32, 7), Some((7, 2)));
        // Two side by side; four on two lines; nothing when the panel is too short.
        assert_eq!(big_layout(2, 32, 12), Some((8, 2)));
        assert_eq!(big_layout(4, 32, 12), Some((6, 2)));
        assert_eq!(big_layout(5, 32, 12), None);
        assert_eq!(big_layout(1, 32, 5), None);
    }
}
