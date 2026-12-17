//! The full-screen app. Every screen is drawn on an 80×24 grid; extra
//! width and height go to lists.

mod clipboard;
mod data_tab;
mod detail;
mod filter;
mod help;
mod ime;
mod input;
mod mylist;
mod player;
mod progress_tab;
mod review;
mod search_tab;
mod theme;
mod widgets;

use std::io::stdout;
use std::time::Duration;

use crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::{DefaultTerminal, Frame};

use crate::dict::Dict;
use crate::entry::{Entry, Filter};
use crate::error::Result;
use crate::text;
use data_tab::DataTab;
use detail::{Detail, Outcome};
use filter::FilterScreen;
use mylist::MyList;
use progress_tab::ProgressTab;
use review::ReviewTab;
use search_tab::SearchTab;

pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 24;

/// Redraw interval while strokes are drawn, and the idle wait otherwise.
const FRAME: Duration = Duration::from_millis(33);
const IDLE: Duration = Duration::from_secs(3600);

const SEARCH: usize = 0;
const MY_LIST: usize = 1;
const REVIEW: usize = 2;
const PROGRESS: usize = 3;
const DATA: usize = 4;

enum Overlay {
    Filter(FilterScreen),
    Help,
}

struct App {
    dict: Dict,
    tab: usize,
    filter: Filter,
    search: SearchTab,
    mylist: MyList,
    review: ReviewTab,
    progress: ProgressTab,
    data: DataTab,
    /// Open entries, the last on top. Esc goes back one.
    stack: Vec<Detail>,
    overlay: Option<Overlay>,
    ime: ime::Ime,
    /// Whether a text box had focus at the last draw.
    typing: Option<bool>,
    too_small: bool,
    quit: bool,
    /// `g` was pressed outside a text box; a second `g` goes to the top.
    pending_g: bool,
    /// A line shown in place of the footer keys until the next key, such as what `y` copied.
    notice: Option<String>,
}

/// Runs the app until the user quits. The terminal is restored on every
/// way out, including errors; ratatui's panic hook covers panics.
pub fn run(dict: Dict) -> Result<()> {
    let mut terminal = ratatui::try_init()?;
    let result = crossterm::execute!(stdout(), EnableBracketedPaste)
        .map_err(Into::into)
        .and_then(|_| App::new(dict))
        .and_then(|mut app| app.run(&mut terminal));
    let _ = crossterm::execute!(stdout(), DisableBracketedPaste);
    ratatui::restore();
    result
}

impl App {
    fn new(dict: Dict) -> Result<App> {
        if let Some(t) = crate::progress::setting(&dict, theme::SETTING).and_then(|s| theme::Theme::parse(&s)) {
            theme::set(t);
        }
        let filter = filter::load(&dict);
        let shown = filter::load_shown(&dict);
        Ok(App {
            dict,
            tab: SEARCH,
            filter,
            search: SearchTab::new(),
            mylist: MyList::new(shown),
            review: ReviewTab::new(),
            progress: ProgressTab::new(),
            data: DataTab::new(),
            stack: Vec::new(),
            overlay: None,
            ime: ime::Ime::default(),
            typing: None,
            too_small: false,
            quit: false,
            pending_g: false,
            notice: None,
        })
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.quit {
            self.sync_ime();
            let mut failed = None;
            terminal.draw(|f| {
                if let Err(e) = self.draw(f) {
                    failed = Some(e);
                }
            })?;
            if let Some(e) = failed {
                return Err(e);
            }
            // While strokes are being drawn, wake for the next frame.
            let player = self.stack.last_mut().and_then(|d| d.player.as_mut());
            let timeout = if player.as_ref().is_some_and(|p| p.playing()) {
                FRAME
            } else {
                IDLE
            };
            if event::poll(timeout)? {
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => self.key(k)?,
                    Event::Paste(s) => self.paste(&s)?,
                    _ => {}
                }
            }
            if let Some(p) = self.stack.last_mut().and_then(|d| d.player.as_mut()) {
                p.tick();
            }
        }
        self.ime.restore();
        Ok(())
    }

    /// True when keys go to a text box.
    fn typing_now(&self) -> bool {
        self.overlay.is_none()
            && self.stack.is_empty()
            && ((self.tab == SEARCH && self.search.editing)
                || (self.tab == MY_LIST && self.mylist.editing)
                || (self.tab == REVIEW && self.review.captures_keys())
                || (self.tab == DATA && self.data.typing()))
    }

    /// Switches the input method off outside text boxes, back on inside.
    /// Review answers are letters, so it stays off there.
    fn sync_ime(&mut self) {
        let now = self.typing_now() && self.tab != REVIEW;
        if self.typing != Some(now) {
            if now {
                self.ime.restore();
            } else {
                self.ime.off();
            }
            self.typing = Some(now);
        }
    }

    fn draw(&mut self, f: &mut Frame) -> Result<()> {
        let area = f.area();
        self.too_small = area.width < MIN_WIDTH || area.height < MIN_HEIGHT;
        let buf = f.buffer_mut();
        // The theme's background under everything (nothing for the terminal theme).
        buf.set_style(area, theme::base());
        if self.too_small {
            draw_too_small(buf, area);
            return Ok(());
        }
        let tab = Some(self.tab);
        let mut cursor = None;
        match &mut self.overlay {
            Some(Overlay::Filter(screen)) => {
                widgets::chrome(buf, area, tab, &screen.keys());
                screen.draw(buf, area);
            }
            Some(Overlay::Help) => {
                widgets::chrome(buf, area, tab, &[("t", "change theme"), ("Esc", "close help")]);
                help::draw(buf, area);
            }
            None => {
                if let Some(d) = self.stack.last_mut() {
                    widgets::chrome(buf, area, tab, &d.keys());
                    let content = Rect::new(area.left(), area.top() + 2, area.width, area.height - 4);
                    d.draw(buf, content, &self.dict)?;
                    d.draw_left(buf, content);
                } else {
                    match self.tab {
                        SEARCH => {
                            widgets::chrome(buf, area, tab, &self.search.keys());
                            cursor = self.search.draw(buf, area, &self.dict, &self.filter)?;
                        }
                        MY_LIST => {
                            widgets::chrome(buf, area, tab, &self.mylist.keys());
                            cursor = self.mylist.draw(buf, area, &self.dict, &self.filter)?;
                        }
                        REVIEW => {
                            widgets::chrome(buf, area, tab, &self.review.keys());
                            cursor = self.review.draw(buf, area, &self.dict)?;
                        }
                        PROGRESS => {
                            widgets::chrome(buf, area, tab, &self.progress.keys());
                            self.progress.draw(buf, area, &self.dict)?;
                        }
                        _ => {
                            widgets::chrome(buf, area, tab, &self.data.keys());
                            cursor = self.data.draw(buf, area);
                        }
                    }
                }
            }
        }
        if let Some(notice) = &self.notice {
            let row = Rect::new(area.left(), area.bottom() - 1, area.width, 1);
            buf.set_string(row.x, row.y, " ".repeat(row.width as usize), theme::base());
            widgets::text(buf, row, 1, row.y, notice, theme::accent());
        }
        if let Some(pos) = cursor {
            f.set_cursor_position(pos);
        }
        Ok(())
    }

    fn key(&mut self, k: KeyEvent) -> Result<()> {
        self.notice = None;
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == KeyCode::Char('c') {
            self.quit = true;
            return Ok(());
        }
        if self.too_small {
            self.quit = k.code == KeyCode::Char('q');
            return Ok(());
        }
        let Some(k) = self.jump_key(k) else {
            return Ok(());
        };
        match &mut self.overlay {
            Some(Overlay::Help) => {
                match k.code {
                    KeyCode::Esc | KeyCode::Char('?' | 'q') => self.overlay = None,
                    KeyCode::Char('t') => {
                        let next = theme::current().next();
                        theme::set(next);
                        crate::progress::set_setting(&self.dict, theme::SETTING, next.name())?;
                    }
                    _ => {}
                }
                return Ok(());
            }
            Some(Overlay::Filter(screen)) => {
                match screen.handle(&self.dict, k)? {
                    filter::Outcome::Stay => {}
                    filter::Outcome::Cancel => self.overlay = None,
                    filter::Outcome::Apply(new, shown) => {
                        self.filter = new;
                        if let Some(shown) = shown {
                            self.mylist.shown = shown;
                        }
                        self.mylist.dirty = true;
                        self.search.dirty = true;
                        self.overlay = None;
                    }
                }
                return Ok(());
            }
            None => {}
        }
        if ctrl && k.code == KeyCode::Char('f') {
            return self.open_filter();
        }
        if self.typing_now() {
            return self.pane_key(k);
        }
        let plain = !ctrl && !k.modifiers.contains(KeyModifiers::ALT);
        match k.code {
            KeyCode::Char('q') if plain => self.quit = true,
            KeyCode::Char('?') if plain => self.overlay = Some(Overlay::Help),
            KeyCode::Char('y') if plain => self.copy()?,
            KeyCode::Char('f') if plain => return self.open_filter(),
            KeyCode::Char('h') if plain => {
                self.filter.outside_hsk = !self.filter.outside_hsk;
                filter::save(&self.dict, &self.filter, None)?;
                self.mylist.dirty = true;
            }
            KeyCode::Char('/') if plain => {
                self.stack.clear();
                if self.tab == MY_LIST {
                    self.mylist.editing = true;
                } else {
                    self.tab = SEARCH;
                    self.search.editing = true;
                }
            }
            KeyCode::Char(c @ '1'..='5') if plain => {
                self.stack.clear();
                self.tab = c as usize - '1' as usize;
                self.mylist.dirty = true;
                self.search.dirty = true;
                if self.tab == REVIEW {
                    self.review.enter(&self.dict)?;
                }
            }
            KeyCode::Char(c) if plain && text::is_han(c) => self.start_search(&c.to_string())?,
            _ => return self.pane_key(k),
        }
        Ok(())
    }

    /// A key for the open entry or the current tab.
    fn pane_key(&mut self, k: KeyEvent) -> Result<()> {
        if let Some(d) = self.stack.last_mut() {
            let outcome = d.handle(&self.dict, k, crate::time::now())?;
            self.mylist.dirty = true;
            self.search.dirty = true;
            match outcome {
                Outcome::Back => {
                    self.stack.pop();
                }
                Outcome::Open(e) => self.open(e)?,
                Outcome::Stay => {}
            }
            return Ok(());
        }
        let opened = match self.tab {
            SEARCH => self.search.key(&self.dict, &self.filter, k)?,
            MY_LIST => self.mylist.key(&self.dict, &self.filter, k)?,
            REVIEW => match self.review.key(&self.dict, k)? {
                review::Action::Open(e) => Some(e),
                review::Action::None => None,
            },
            PROGRESS => {
                if let progress_tab::Action::List(level, words) = self.progress.key(k) {
                    // Show that level in the full list: the filter changes, and says so.
                    self.filter = Filter {
                        levels: [level].into(),
                        chars: !words,
                        words,
                        outside_hsk: self.filter.outside_hsk,
                        statuses: self.filter.statuses,
                    };
                    filter::save(&self.dict, &self.filter, None)?;
                    self.tab = SEARCH;
                    self.search.input.clear();
                    self.search.editing = false;
                    self.mylist.dirty = true;
                }
                None
            }
            _ => {
                self.data.key(&self.dict, k);
                self.mylist.dirty = true;
                self.search.dirty = true;
                None
            }
        };
        if let Some(e) = opened {
            self.open(e)?;
        }
        Ok(())
    }

    /// `y`: copies the open entry (or the word selected in it) or the list's selected entry.
    fn copy(&mut self) -> Result<()> {
        let text = match self.stack.last() {
            Some(d) => Some(d.copy_text().to_string()),
            None => match self.tab {
                SEARCH => self.search.selected(&self.dict, &self.filter)?.map(|e| e.simp),
                MY_LIST => self.mylist.selected().map(|e| e.simp.clone()),
                _ => None,
            },
        };
        if let Some(text) = text {
            self.notice = Some(clipboard::copy(&text));
        }
        Ok(())
    }

    fn open(&mut self, e: Entry) -> Result<()> {
        self.stack.push(Detail::new(&self.dict, e)?);
        Ok(())
    }

    fn open_filter(&mut self) -> Result<()> {
        let shown = (self.tab == MY_LIST && self.stack.is_empty()).then_some(self.mylist.shown);
        self.overlay = Some(Overlay::Filter(FilterScreen::new(&self.dict, &self.filter, shown)?));
        Ok(())
    }

    /// Pasted text goes into the box that has focus; anywhere else it
    /// opens Search with that text.
    fn paste(&mut self, s: &str) -> Result<()> {
        if self.overlay.is_some() || self.too_small {
            return Ok(());
        }
        if self.typing_now() {
            if self.tab == SEARCH {
                self.search.input.insert_str(s);
                self.search.refresh(&self.dict, &self.filter)?;
            } else if self.tab == REVIEW {
                self.review.paste(s);
            } else if self.tab == DATA {
                self.data.paste(s);
            } else {
                self.mylist.input.insert_str(s);
                self.mylist.dirty = true;
            }
            return Ok(());
        }
        let cleaned = text::clean(s);
        if cleaned.is_empty() {
            return Ok(());
        }
        self.start_search(&cleaned)
    }

    /// Outside a text box, `gg` and `G` become Home and End, which every list and screen
    /// takes as top and bottom. Returns `None` for a first `g`, which waits for the second.
    fn jump_key(&mut self, k: KeyEvent) -> Option<KeyEvent> {
        let pending = std::mem::take(&mut self.pending_g);
        if self.typing_now() || k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
            return Some(k);
        }
        match k.code {
            KeyCode::Char('g') if pending => Some(KeyEvent::from(KeyCode::Home)),
            KeyCode::Char('g') => {
                self.pending_g = true;
                None
            }
            KeyCode::Char('G') => Some(KeyEvent::from(KeyCode::End)),
            _ => Some(k),
        }
    }

    fn start_search(&mut self, s: &str) -> Result<()> {
        self.stack.clear();
        self.tab = SEARCH;
        self.search.start(&self.dict, &self.filter, s)
    }
}

/// The window is smaller than 80×24.
fn draw_too_small(buf: &mut Buffer, area: Rect) {
    let lines = [
        (
            6,
            format!("This terminal is {}×{}.", area.width, area.height),
            theme::fg(),
        ),
        (
            8,
            format!("{} needs at least {MIN_WIDTH}×{MIN_HEIGHT}.", crate::brand::NAME),
            theme::fg(),
        ),
        (
            10,
            "Enlarge the window or lower the font size.".to_string(),
            theme::dim(),
        ),
    ];
    for (y, s, style) in lines {
        if y < area.height {
            for (i, part) in widgets::wrap(&s, area.width.saturating_sub(4) as usize)
                .iter()
                .enumerate()
            {
                widgets::text(buf, area, 3.min(area.width), y + i as u16, part, style);
            }
        }
    }
    if area.height > 12 {
        widgets::pieces(
            buf,
            area,
            3.min(area.width),
            12,
            &[("q", theme::accent_bold()), (" quit", theme::dim())],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn screen(app: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| app.draw(f).unwrap()).unwrap();
        let buf = t.backend().buffer();
        let mut out = String::new();
        for row in buf.content.chunks(w as usize) {
            out.extend(row.iter().map(|c| c.symbol()));
            out.push('\n');
        }
        out
    }

    fn press(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE)).unwrap();
    }

    #[test]
    fn screens_at_minimum_size() {
        let mut app = App::new(crate::testutil::dict()).unwrap();
        let s = screen(&mut app, 80, 24);
        assert!(
            s.contains("All entries") && s.contains("Hanzi") && s.contains("Meaning"),
            "{s}"
        );
        app.paste("爱\n").unwrap();
        let s = screen(&mut app, 80, 24);
        assert!(s.contains("Search  爱"), "{s}");
        press(&mut app, KeyCode::Enter);
        let s = screen(&mut app, 80, 24);
        assert!(s.contains("Meanings") && s.contains("Esc back"), "{s}");
        press(&mut app, KeyCode::Char('l'));
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('2'));
        let s = screen(&mut app, 80, 24);
        assert!(s.contains("learning") && s.contains("1 to 1 of 1"), "{s}");
        press(&mut app, KeyCode::Char('f'));
        assert!(screen(&mut app, 80, 24).contains("Status   [x] learning"));
        press(&mut app, KeyCode::Esc);
        assert!(screen(&mut app, 60, 18).contains("This terminal is 60×18."));
        press(&mut app, KeyCode::Char('q'));
        assert!(app.quit);
    }

    /// Search starts with its box released, so letters are keys; `/` gives it focus, Esc
    /// gives the keys back.
    #[test]
    fn typing_searches_and_jump_keys_move() {
        let mut app = App::new(crate::testutil::dict()).unwrap();
        assert!(screen(&mut app, 80, 24).contains("Search  press / to type"));
        press(&mut app, KeyCode::Char('j'));
        assert!(app.search.input.is_empty(), "j moves, it does not type");
        press(&mut app, KeyCode::Char('/'));
        // The hint is on the rule above the empty box, not in it, where composed text would cover it.
        let s = screen(&mut app, 80, 24);
        let lines: Vec<&str> = s.lines().collect();
        assert!(lines[1].contains("pinyin or English; Esc for other keys"), "{s}");
        assert!(lines[2].starts_with(" Search      "), "{s}");
        for c in "love".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        let s = screen(&mut app, 80, 24);
        assert!(
            s.contains("Search  love") && s.contains("Search results") && s.contains("爱"),
            "{s}"
        );
        assert!(!app.quit);
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Esc);
        assert!(screen(&mut app, 80, 24).contains("press / to type"));
        // The fixture's full list is short: G shows its end, gg its start.
        press(&mut app, KeyCode::Char('G'));
        let end = screen(&mut app, 80, 24);
        press(&mut app, KeyCode::Char('g'));
        press(&mut app, KeyCode::Char('g'));
        let start = screen(&mut app, 80, 24);
        assert_ne!(end, start);
        assert!(start.contains(" 1 to "), "{start}");
        // h shows the entries outside HSK, and is remembered.
        assert!(!app.filter.outside_hsk);
        press(&mut app, KeyCode::Char('h'));
        assert!(app.filter.outside_hsk && filter::load(&app.dict).outside_hsk);
        assert!(screen(&mut app, 80, 24).contains("HSK: all + outside HSK"));
        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('q'));
        assert!(!app.quit, "q types in the box");
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.quit);
    }

    /// Thousands of keys from a fixed pseudo-random sequence, drawn at many window sizes: no
    /// panic and no error. The Data tab is left out, since Enter there writes files.
    #[test]
    fn key_mash_never_crashes() {
        let mut app = App::new(crate::testutil::dict()).unwrap();
        let keys = [
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::Enter,
            KeyCode::Esc,
            KeyCode::Tab,
            KeyCode::BackTab,
            KeyCode::Backspace,
            KeyCode::Char(' '),
            KeyCode::Char('/'),
            KeyCode::Char('?'),
            KeyCode::Char('f'),
            KeyCode::Char('1'),
            KeyCode::Char('2'),
            KeyCode::Char('3'),
            KeyCode::Char('4'),
            KeyCode::Char('a'),
            KeyCode::Char('e'),
            KeyCode::Char('j'),
            KeyCode::Char('k'),
            KeyCode::Char('l'),
            KeyCode::Char('m'),
            KeyCode::Char('n'),
            KeyCode::Char('o'),
            KeyCode::Char('r'),
            KeyCode::Char('s'),
            KeyCode::Char('t'),
            KeyCode::Char('w'),
            KeyCode::Char('+'),
            KeyCode::Char('1'),
            KeyCode::Char('爱'),
            KeyCode::Char('y'),
            KeyCode::Char('i'),
            KeyCode::Char('g'),
            KeyCode::Char('G'),
            KeyCode::Char('h'),
            KeyCode::Char('p'),
            KeyCode::Char('q'),
        ];
        let sizes = [(80, 24), (81, 25), (120, 40), (200, 60), (79, 24), (10, 3), (1, 1)];
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        for step in 0..4000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let key = keys[(seed % keys.len() as u64) as usize];
            press(&mut app, key);
            app.quit = false;
            if step % 7 == 0 {
                let (w, h) = sizes[(seed >> 32) as usize % sizes.len()];
                screen(&mut app, w, h);
            }
        }
    }

    #[test]
    fn progress_and_data_screens() {
        let mut app = App::new(crate::testutil::dict()).unwrap();
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('4'));
        let s = screen(&mut app, 80, 24);
        assert!(s.contains("HSK 1") && s.contains("█ known"), "{s}");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.tab, SEARCH);
        assert!(screen(&mut app, 80, 24).contains("HSK: 1 · characters"));
        press(&mut app, KeyCode::Char('5'));
        // Format, export folder, Export, then the import file.
        for _ in 0..3 {
            press(&mut app, KeyCode::Tab);
        }
        app.paste("/nonexistent/x.json").unwrap();
        press(&mut app, KeyCode::Enter);
        let s = screen(&mut app, 80, 24);
        assert!(s.contains("There is no file or folder at /nonexistent/x.json."), "{s}");
        press(&mut app, KeyCode::Char('q'));
        assert!(!app.quit, "q types into the path box");
    }

    #[test]
    fn a_review_session() {
        let mut app = App::new(crate::testutil::dict()).unwrap();
        assert!(screen(&mut app, 80, 24).contains("All entries"));
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('3'));
        assert!(screen(&mut app, 80, 24).contains("Nothing to review right now."));
        let ai = crate::entry::by_hanzi(&app.dict, "爱").unwrap().remove(0);
        crate::progress::set_status(&app.dict, &ai, crate::progress::Status::Learning, 0).unwrap();
        press(&mut app, KeyCode::Char('1'));
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('3'));
        // Arriving only counts the cards; Enter starts.
        let s = screen(&mut app, 80, 24);
        assert!(
            s.contains("1 card due for review.") && s.contains("Enter start review"),
            "{s}"
        );
        press(&mut app, KeyCode::Enter);
        assert!(screen(&mut app, 80, 24).contains("Card 1 of 1"));
        for c in "ai2".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        let s = screen(&mut app, 80, 24);
        assert!(s.contains("Not quite") && s.contains("Answer ai4"), "{s}");
        press(&mut app, KeyCode::Char('t'));
        for c in "ai4".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        assert!(screen(&mut app, 80, 24).contains("Correct"));
        press(&mut app, KeyCode::Char('3'));
        let s = screen(&mut app, 80, 24);
        assert!(s.contains("Session done: 1 right, 0 wrong."), "{s}");
        let ratings: Vec<u8> = app
            .dict
            .db
            .prepare("SELECT rating FROM reviews")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(ratings, [3], "the mistyped answer was taken back");
    }

    /// Search shows each entry's status, filters by status, and `y` copies the selected entry.
    #[test]
    fn statuses_in_search_and_copy() {
        let mut app = App::new(crate::testutil::dict()).unwrap();
        let ai = crate::entry::by_hanzi(&app.dict, "爱").unwrap().remove(0);
        crate::progress::set_status(&app.dict, &ai, crate::progress::Status::Learning, 0).unwrap();
        let s = screen(&mut app, 100, 30);
        assert!(
            s.contains("Status") && s.contains("learning") && s.contains("new"),
            "{s}"
        );
        // Only learning: the full list is 爱 alone.
        app.filter.statuses = [false, true, false];
        let s = screen(&mut app, 100, 30);
        assert!(
            s.contains("1 to 1 of 1") && s.contains("HSK: all levels · learning"),
            "{s}"
        );
        press(&mut app, KeyCode::Char('y'));
        let s = screen(&mut app, 100, 30);
        assert!(s.contains(" Copied 爱") && s.contains("to the clipboard."), "{s}");
        // Marking it new from its entry takes it off the list.
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('n'));
        press(&mut app, KeyCode::Esc);
        assert!(screen(&mut app, 100, 30).contains("Nothing matches the filter."));
        // A search whose matches all have another status says so.
        press(&mut app, KeyCode::Char('/'));
        for c in "love".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        let s = screen(&mut app, 100, 30);
        assert!(s.contains("No match in HSK that is learning."), "{s}");
        // The filter screen opened from Search ticks the statuses.
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('f'));
        let s = screen(&mut app, 100, 30);
        assert!(s.contains("Status   [ ] new   [x] learning   [ ] known"), "{s}");
    }
}
