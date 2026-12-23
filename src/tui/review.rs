//! The Review tab (asking, right, wrong and no cards due): the card
//! shows the Chinese, you type the pinyin with tone numbers.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::input::TextInput;
use super::player::draw_cells;
use super::theme;
use super::widgets::{pieces, text, wrap};
use crate::dict::Dict;
use crate::entry::{self, Entry};
use crate::error::Result;
use crate::pinyin;
use crate::progress::{self, Review, Status};
use crate::strokes;
use crate::text::{is_han, pad, width};

/// A wrong answer, kept so that `t` can take it back.
struct Wrong {
    typed: Vec<(String, bool)>,
    answer: Vec<(String, bool)>,
    explain: Option<String>,
    reviewed_at: i64,
    before: (Status, i64),
}

enum Stage {
    Asking,
    Correct {
        typed: String,
        choice: u8,
    },
    Wrong(Wrong),
    /// No session: before one starts (Enter starts it), or after it ended.
    Done,
}

pub struct ReviewTab {
    queue: Vec<Entry>,
    pos: usize,
    input: TextInput,
    stage: Stage,
    hint: bool,
    /// Asks for letters when Chinese was typed.
    note: Option<String>,
    /// Drawings of the current card's characters (one or two), or none.
    drawings: Vec<strokes::Drawing>,
    right: usize,
    wrong: usize,
    /// Cards due, counted on arrival, after a session and on each key between sessions.
    due: usize,
}

/// What a key asks the app to do.
pub enum Action {
    None,
    Open(Entry),
}

impl ReviewTab {
    pub fn new() -> ReviewTab {
        ReviewTab {
            queue: Vec::new(),
            pos: 0,
            input: TextInput::default(),
            stage: Stage::Done,
            hint: false,
            note: None,
            drawings: Vec::new(),
            right: 0,
            wrong: 0,
            due: 0,
        }
    }

    /// On arrival: a running session goes on; otherwise the cards due are counted and wait
    /// for Enter, so that opening the tab never starts a session.
    pub fn enter(&mut self, dict: &Dict) -> Result<()> {
        if !matches!(self.stage, Stage::Done) {
            return Ok(());
        }
        self.right = 0;
        self.wrong = 0;
        self.due = progress::due(dict, crate::time::now())?.len();
        Ok(())
    }

    /// Starts a session with the cards due now.
    fn start(&mut self, dict: &Dict) -> Result<()> {
        self.queue = progress::due(dict, crate::time::now())?;
        self.pos = 0;
        self.right = 0;
        self.wrong = 0;
        if !self.queue.is_empty() {
            self.ask(dict)?;
        }
        Ok(())
    }

    fn ask(&mut self, dict: &Dict) -> Result<()> {
        self.stage = Stage::Asking;
        self.input.clear();
        self.hint = false;
        self.note = None;
        self.drawings.clear();
        let e = &self.queue[self.pos];
        if e.len <= 2 {
            for c in e.simp.chars() {
                match strokes::load(dict, c)? {
                    Some(d) => self.drawings.push(d),
                    None => {
                        self.drawings.clear();
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    fn next(&mut self, dict: &Dict) -> Result<()> {
        self.pos += 1;
        if self.pos < self.queue.len() {
            self.ask(dict)
        } else {
            self.stage = Stage::Done;
            self.due = progress::due(dict, crate::time::now())?.len();
            Ok(())
        }
    }

    /// True while the answer box or the rating takes every key.
    pub fn captures_keys(&self) -> bool {
        matches!(self.stage, Stage::Asking | Stage::Correct { .. })
    }

    pub fn paste(&mut self, s: &str) {
        if matches!(self.stage, Stage::Asking) {
            self.input.insert_str(s);
        }
    }

    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        match self.stage {
            Stage::Asking => {
                vec![
                    ("Enter", "check"),
                    ("Tab", if self.hint { "hide hint" } else { "show hint" }),
                    ("Esc", "end session"),
                ]
            }
            Stage::Correct { .. } => vec![("1", "again"), ("2", "hard"), ("3 / Enter", "good"), ("4", "easy")],
            Stage::Wrong(_) => vec![
                ("Enter", "next card"),
                ("t", "I mistyped, ask again"),
                ("o", "open entry"),
            ],
            Stage::Done if self.due > 0 => vec![("Enter", "start review"), ("1", "search"), ("q", "quit")],
            Stage::Done => vec![("1", "search"), ("q", "quit")],
        }
    }

    pub fn key(&mut self, dict: &Dict, key: KeyEvent) -> Result<Action> {
        match &mut self.stage {
            Stage::Asking => match key.code {
                KeyCode::Enter => self.check(dict)?,
                KeyCode::Tab => self.hint = !self.hint,
                KeyCode::Esc => {
                    self.stage = Stage::Done;
                    self.due = progress::due(dict, crate::time::now())?.len();
                }
                _ => {
                    self.input.handle(key);
                }
            },
            Stage::Correct { typed, choice } => {
                let rating = match key.code {
                    KeyCode::Char(c @ '1'..='4') => c as u8 - b'0',
                    KeyCode::Enter => *choice,
                    KeyCode::Left => {
                        *choice = (*choice - 1).max(1);
                        return Ok(Action::None);
                    }
                    KeyCode::Right => {
                        *choice = (*choice + 1).min(4);
                        return Ok(Action::None);
                    }
                    _ => return Ok(Action::None),
                };
                let r = Review {
                    reviewed_at: crate::time::now(),
                    typed: typed.clone(),
                    correct: true,
                    rating,
                };
                progress::review(dict, &self.queue[self.pos], &r)?;
                self.right += 1;
                self.next(dict)?;
            }
            Stage::Wrong(w) => match key.code {
                KeyCode::Enter => self.next(dict)?,
                KeyCode::Char('t') => {
                    let e = self.queue[self.pos].clone();
                    progress::undo_review(dict, &e, w.reviewed_at, w.before)?;
                    // The card was put back at the end; take that copy out.
                    self.queue.pop();
                    self.wrong -= 1;
                    self.ask(dict)?;
                }
                KeyCode::Char('o') => return Ok(Action::Open(self.queue[self.pos].clone())),
                _ => {}
            },
            Stage::Done => {
                if key.code == KeyCode::Enter {
                    self.start(dict)?;
                } else {
                    self.due = progress::due(dict, crate::time::now())?.len();
                }
            }
        }
        Ok(Action::None)
    }

    fn check(&mut self, dict: &Dict) -> Result<()> {
        let typed = self.input.text().trim().to_string();
        if typed.is_empty() {
            return Ok(());
        }
        let e = self.queue[self.pos].clone();
        if typed.chars().any(is_han) {
            // A fixed example: the card's own reading would give the answer away.
            self.note = Some("Type the pinyin in letters, with tone numbers: ni3 hao3".to_string());
            return Ok(());
        }
        self.note = None;
        // A single character accepts any of its readings.
        let correct = pinyin::answer_matches(&typed, &e.pinyin)
            || (e.is_char
                && entry::readings(dict, &e.simp)?
                    .iter()
                    .any(|r| pinyin::answer_matches(&typed, r)));
        if correct {
            self.stage = Stage::Correct { typed, choice: 3 };
            return Ok(());
        }
        let before = progress::record_of(dict, &e)?.unwrap_or((Status::Learning, 0));
        let reviewed_at = crate::time::now();
        let r = Review {
            reviewed_at,
            typed: typed.clone(),
            correct: false,
            rating: 1,
        };
        progress::review(dict, &e, &r)?;
        self.wrong += 1;
        // A missed card comes back at the end of the session.
        self.queue.push(e.clone());
        let (typed_parts, answer, explain) = compare(dict, &typed, &e)?;
        self.stage = Stage::Wrong(Wrong {
            typed: typed_parts,
            answer,
            explain,
            reviewed_at,
            before,
        });
        Ok(())
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect, dict: &Dict) -> Result<Option<(u16, u16)>> {
        if matches!(self.stage, Stage::Done) {
            self.draw_done(buf, area, dict)?;
            return Ok(None);
        }
        let e = &self.queue[self.pos];
        text(
            buf,
            area,
            1,
            2,
            &format!("Card {} of {}", self.pos + 1, self.queue.len()),
            theme::dim(),
        );
        if let Stage::Correct { typed, choice } = &self.stage {
            self.draw_correct(buf, area, dict, typed, *choice)?;
            return Ok(None);
        }
        // The characters drawn large, then the word at normal size.
        let mid = area.width / 2;
        match self.drawings.len() {
            1 => draw_cells(buf, mid - 16, 3, &self.drawings[0].cells(usize::MAX, 0.0, false)),
            2 => {
                draw_cells(buf, mid - 33, 3, &self.drawings[0].cells(usize::MAX, 0.0, false));
                draw_cells(buf, mid + 1, 3, &self.drawings[1].cells(usize::MAX, 0.0, false));
            }
            _ => {}
        }
        let word_y = if self.drawings.is_empty() { 10 } else { 19 };
        let w = width(&e.simp) as u16;
        if let Stage::Wrong(wrong) = &self.stage {
            if self.drawings.is_empty() {
                text(buf, area, mid - w / 2, word_y, &e.simp, theme::bold());
            }
            draw_wrong(buf, area, wrong);
            return Ok(None);
        }
        text(buf, area, mid - w / 2, word_y, &e.simp, theme::bold());
        let x = mid - 16;
        let start = text(buf, area, x, 21, "Type the pinyin  ", theme::dim());
        let (before, after) = self.input.view(area.right().saturating_sub(start + 2) as usize);
        let cursor = text(buf, area, start, 21, &before, theme::bold());
        text(buf, area, cursor, 21, &after, theme::bold());
        if let Some(note) = &self.note {
            text(buf, area, x, 20, note, theme::accent());
        } else if self.hint {
            text(buf, area, x, 20, &format!("Hint: {}", e.gloss), theme::dim());
        }
        Ok(Some((cursor, 21)))
    }

    fn draw_correct(&self, buf: &mut Buffer, area: Rect, dict: &Dict, typed: &str, choice: u8) -> Result<()> {
        let e = &self.queue[self.pos];
        if e.is_char && self.drawings.len() == 1 {
            draw_cells(buf, 0, 3, &self.drawings[0].cells(usize::MAX, 0.0, false));
        } else {
            let w = width(&e.simp) as u16;
            text(buf, area, 16u16.saturating_sub(w / 2), 8, &e.simp, theme::bold());
        }
        let x = 35;
        text(
            buf,
            area,
            x,
            4,
            "Correct",
            theme::ok().add_modifier(ratatui::style::Modifier::BOLD),
        );
        let mut parts = vec![("You typed ", theme::dim()), (typed, theme::fg())];
        if !pinyin::answer_matches(typed, &e.pinyin) {
            parts.push(("  another reading of ", theme::dim()));
            parts.push((&e.simp, theme::dim()));
        }
        pieces(buf, area, x, 6, &parts);
        pieces(
            buf,
            area,
            x,
            8,
            &[
                (&e.simp, theme::bold()),
                ("  ", theme::fg()),
                (&e.display, theme::bold()),
            ],
        );
        let room = area.right().saturating_sub(x + 1) as usize;
        for (y, line) in (10..14).zip(meaning_lines(&meanings(dict, e)?, room)) {
            text(buf, area, x, y, &line, theme::fg());
        }
        text(buf, area, x, 15, "Did you remember the meaning too?", theme::fg());
        text(
            buf,
            area,
            x,
            16,
            "Rate how hard it was. 1 if you did not.",
            theme::dim(),
        );
        let buttons = [
            (1u8, " 1 Again ", 35u16),
            (2, " 2 Hard ", 46),
            (3, " 3 Good ", 56),
            (4, " 4 Easy ", 66),
        ];
        for (n, label, bx) in buttons {
            let style = if n == choice { theme::selected() } else { theme::fg() };
            text(buf, area, bx, 18, label, style);
        }
        Ok(())
    }

    fn draw_done(&self, buf: &mut Buffer, area: Rect, dict: &Dict) -> Result<()> {
        let reviewed = self.right + self.wrong;
        let cards = |n: usize| {
            if n == 1 {
                "1 card".to_string()
            } else {
                format!("{n} cards")
            }
        };
        if reviewed == 0 && self.due > 0 {
            text(
                buf,
                area,
                3,
                6,
                &format!("{} due for review.", cards(self.due)),
                theme::fg(),
            );
            pieces(
                buf,
                area,
                3,
                8,
                &[
                    ("Press ", theme::dim()),
                    ("Enter", theme::accent_bold()),
                    (" to start.", theme::dim()),
                ],
            );
            return Ok(());
        }
        if reviewed == 0 {
            text(buf, area, 3, 6, "Nothing to review right now.", theme::fg());
            text(
                buf,
                area,
                3,
                8,
                "Mark a character or word as learning (l) and it appears here.",
                theme::dim(),
            );
            text(
                buf,
                area,
                3,
                9,
                "Cards you have rated come back when they are due.",
                theme::dim(),
            );
        } else {
            text(
                buf,
                area,
                3,
                6,
                &format!("Session done: {} right, {} wrong.", self.right, self.wrong),
                theme::fg(),
            );
        }
        let now = crate::time::now();
        let line = if self.due > 0 {
            format!("{} still due. Press Enter to start a new session.", self.due)
        } else if let Some(t) = progress::next_due(dict, now)? {
            format!("The next card is due {}.", when(t - now))
        } else {
            String::new()
        };
        text(buf, area, 3, 11, &line, theme::dim());
        Ok(())
    }
}

/// `in 5 minutes`, `in 3 hours`, `in 2 days`.
fn when(secs: i64) -> String {
    let (n, unit) = match secs {
        s if s < 3600 => ((s + 59) / 60, "minute"),
        s if s < 86_400 => ((s + 1800) / 3600, "hour"),
        s => ((s + 43_200) / 86_400, "day"),
    };
    format!("in {n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// Meanings for the Correct screen: by word type.
fn meanings(dict: &Dict, e: &Entry) -> Result<Vec<(String, Vec<String>)>> {
    let d = entry::details(dict, e)?;
    if !d.senses.is_empty() {
        return Ok(d.senses);
    }
    Ok(vec![(d.word_type.unwrap_or_default(), d.defs)])
}

/// Lays the meanings out in `room` cells: the word type in a column on their left, or on
/// lines of its own when it is too long for one (`noun, adjective, adverb`).
fn meaning_lines(groups: &[(String, Vec<String>)], room: usize) -> Vec<String> {
    // `auxiliary verb`, the longest single word type.
    const LONGEST: usize = 14;
    let widest = groups.iter().map(|(pos, _)| width(pos)).filter(|&w| w <= LONGEST).max();
    let column = widest.unwrap_or(0).max(6) + 1;
    let mut lines = Vec::new();
    for (pos, list) in groups {
        let mut head = pos.as_str();
        if width(pos) >= column {
            lines.extend(wrap(pos, room));
            head = "";
        }
        for m in list {
            for line in wrap(m, room.saturating_sub(column)) {
                lines.push(format!("{}{line}", pad(head, column)));
                head = "";
            }
        }
    }
    lines
}

/// Splits a wrong answer into syllables, marking the typed ones that differ
/// and the answer's ones that were missed. When a typed syllable is another
/// reading of that character, says so.
type Parts = Vec<(String, bool)>;
fn compare(dict: &Dict, typed: &str, e: &Entry) -> Result<(Parts, Parts, Option<String>)> {
    let answer = pinyin::syllables_of(&e.pinyin);
    let numbered = |letters: &str, tone: u8| format!("{letters}{tone}");
    let answer_parts: Parts = answer.iter().map(|s| (numbered(&s.letters, s.tone), true)).collect();
    let Some(got) = pinyin::parse_query(typed).filter(|g| g.len() == answer.len()) else {
        return Ok((vec![(typed.to_string(), false)], answer_parts, None));
    };
    let chars: Vec<char> = e.simp.chars().collect();
    let mut typed_parts = Vec::new();
    let mut answer_parts = Vec::new();
    let mut explain = None;
    for (i, (g, a)) in got.iter().zip(&answer).enumerate() {
        let tone = g.tone.unwrap_or(5);
        let same = g.letters == a.letters && tone == a.tone;
        let shown = match g.tone {
            Some(t) => numbered(&g.letters, t),
            None => g.letters.clone(),
        };
        typed_parts.push((shown, same));
        answer_parts.push((numbered(&a.letters, a.tone), same));
        if !same && explain.is_none() && chars.len() == answer.len() {
            let c = chars[i].to_string();
            let reading = numbered(&g.letters, tone);
            if entry::readings(dict, &c)?.contains(&reading) {
                explain = Some(format!(
                    "{c} is read {} elsewhere, but {} in {} ({}).",
                    pinyin::mark(&g.letters, tone),
                    pinyin::mark(&a.letters, a.tone),
                    e.simp,
                    e.gloss
                ));
            }
        }
    }
    Ok((typed_parts, answer_parts, explain))
}

/// Rows 19 to 21 of the screen after a wrong answer.
fn draw_wrong(buf: &mut Buffer, area: Rect, w: &Wrong) {
    let err_bold = theme::err().add_modifier(ratatui::style::Modifier::BOLD);
    let ok_bold = theme::ok().add_modifier(ratatui::style::Modifier::BOLD);
    text(buf, area, 1, 19, "Not quite", err_bold);
    let mut x = text(buf, area, 14, 19, "You typed ", theme::dim());
    x = syllables(buf, area, x, &w.typed, theme::err());
    x = text(buf, area, x, 19, "  Answer ", theme::dim());
    syllables(buf, area, x, &w.answer, ok_bold);
    let mut y = 20;
    if let Some(explain) = &w.explain {
        text(buf, area, 14, y, explain, theme::fg());
        y += 1;
    }
    text(buf, area, 14, y, "This card comes back soon.", theme::dim());
}

/// Syllables separated by spaces; those that are not `same` in `style`.
fn syllables(buf: &mut Buffer, area: Rect, x: u16, parts: &[(String, bool)], style: Style) -> u16 {
    let mut x = x;
    for (s, same) in parts {
        x = text(buf, area, x, 19, s, if *same { theme::fg() } else { style });
        x = text(buf, area, x, 19, " ", theme::fg());
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(groups: &[(&str, &str)], room: usize) -> Vec<String> {
        let groups: Vec<_> = groups
            .iter()
            .map(|(pos, m)| (pos.to_string(), vec![m.to_string()]))
            .collect();
        meaning_lines(&groups, room)
    }

    #[test]
    fn word_types_stay_apart_from_meanings() {
        assert_eq!(
            lines(&[("noun", "love"), ("verb", "to love")], 40),
            ["noun   love", "verb   to love"]
        );
        assert_eq!(
            lines(&[("adjective", "spicy; hot; biting"), ("verb", "to sting")], 22),
            ["adjective spicy; hot;", "          biting", "verb      to sting"]
        );
        // Too long for the column, even for the whole line.
        assert_eq!(
            lines(&[("noun, adjective, adverb", "difficulty")], 18),
            ["noun, adjective,", "adverb", "       difficulty"]
        );
    }
}
