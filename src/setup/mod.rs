//! `xuexi setup`: downloads the sources and builds `dictionary.db`.
//! Progress is drawn in place under the command.

pub mod build;
pub mod download;
pub mod sources;

use std::fs;
use std::io::{IsTerminal, Write, stdout};
use std::path::PathBuf;
use std::process::Command;

use crossterm::cursor::MoveToPreviousLine;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::style::{Color, Stylize};
use crossterm::terminal::{self, Clear, ClearType};
use crossterm::{execute, queue};

use crate::dict::{self, Health};
use crate::error::{Result, err};
use crate::paths;
use sources::Source;

struct Row {
    label: &'static str,
    source: &'static str,
    files: &'static [&'static Source],
    /// Setup can finish without it.
    optional: bool,
    /// Lower-case name used in messages ("sentences").
    noun: &'static str,
}

const ROWS: [Row; 6] = [
    Row {
        label: "Characters",
        source: "hanzidict",
        files: &[
            &sources::HANZIDICT_CHARACTERS,
            &sources::HANZIDICT_READINGS,
            &sources::HANZIDICT_GLOSSES,
        ],
        optional: false,
        noun: "characters",
    },
    Row {
        label: "Words",
        source: "CC-CEDICT",
        files: &[&sources::CEDICT],
        optional: false,
        noun: "words",
    },
    Row {
        label: "HSK levels",
        source: "ofou/hsk",
        files: &[&sources::HSK_CHARACTERS, &sources::HSK_WORDS],
        optional: false,
        noun: "HSK levels",
    },
    Row {
        label: "Sentences",
        source: "Tatoeba",
        files: &[
            &sources::TATOEBA_CMN,
            &sources::TATOEBA_LINKS,
            &sources::TATOEBA_ENG,
            &sources::TATOEBA_TRANSCRIPTIONS,
        ],
        optional: true,
        noun: "sentences",
    },
    Row {
        label: "Strokes",
        source: "Make Me a Hanzi",
        files: &[&sources::STROKES],
        optional: true,
        noun: "strokes",
    },
    Row {
        label: "Radicals",
        source: "Unihan",
        files: &[&sources::UNIHAN, &sources::CJK_RADICALS],
        optional: true,
        noun: "radicals of rare characters",
    },
];

#[derive(Clone)]
enum State {
    Waiting,
    Working(String),
    Done,
    Skipped,
    Failed,
    Found,
    NotFound,
}

impl State {
    fn styled(&self) -> String {
        match self {
            State::Waiting => "waiting".dim().to_string(),
            State::Working(s) => s.clone().with(Color::DarkYellow).to_string(),
            State::Done => "done".with(Color::DarkGreen).to_string(),
            State::Found => "found".with(Color::DarkGreen).to_string(),
            State::Skipped => "skipped".dim().to_string(),
            State::Failed => "failed".with(Color::DarkRed).to_string(),
            State::NotFound => "not found".with(Color::DarkRed).to_string(),
        }
    }

    fn plain(&self) -> String {
        match self {
            State::Waiting => "waiting".into(),
            State::Working(s) => s.clone(),
            State::Done => "done".into(),
            State::Found => "found".into(),
            State::Skipped => "skipped".into(),
            State::Failed => "failed".into(),
            State::NotFound => "not found".into(),
        }
    }
}

/// The progress board. On a terminal it redraws in place; otherwise it
/// prints one line per finished step.
struct Board {
    tty: bool,
    labels: Vec<(&'static str, &'static str)>,
    states: Vec<State>,
    /// Lines printed below the rows (an error and its keys).
    extra: usize,
}

impl Board {
    fn new(tty: bool) -> Board {
        let mut labels: Vec<_> = ROWS.iter().map(|r| (r.label, r.source)).collect();
        labels.push(("Search index", ""));
        labels.push(("Fonts", "Noto CJK"));
        let states = vec![State::Waiting; labels.len()];
        Board {
            tty,
            labels,
            states,
            extra: 0,
        }
    }

    fn line(&self, i: usize) -> String {
        let (label, source) = self.labels[i];
        let state = if self.tty && crate::cli::use_color() {
            self.states[i].styled()
        } else {
            self.states[i].plain()
        };
        format!("    {label:<12} {source:<25} {state}")
    }

    /// Lines from the first row to the bottom of what is printed.
    fn height(&self) -> u16 {
        (self.labels.len() * 2 + 1 + self.extra) as u16
    }

    fn start(&self) -> Result<()> {
        let mut out = stdout();
        writeln!(
            out,
            "\n  Building the dictionary. This needs a network connection once.\n"
        )?;
        if self.tty {
            self.print_rows()?;
            writeln!(
                out,
                "  {}",
                if crate::cli::use_color() {
                    "Ctrl-C stops; run setup again to resume.".dim().to_string()
                } else {
                    "Ctrl-C stops; run setup again to resume.".to_string()
                }
            )?;
        }
        Ok(())
    }

    fn print_rows(&self) -> Result<()> {
        let mut out = stdout();
        for i in 0..self.labels.len() {
            writeln!(out, "{}\n", self.line(i))?;
        }
        Ok(())
    }

    fn set(&mut self, i: usize, state: State) -> Result<()> {
        let finished = !matches!(state, State::Waiting | State::Working(_));
        self.states[i] = state;
        if !self.tty {
            if finished {
                say!("{}", self.line(i));
            }
            return Ok(());
        }
        let mut out = stdout();
        let up = self.height() - (i as u16) * 2;
        queue!(out, MoveToPreviousLine(up), Clear(ClearType::CurrentLine))?;
        write!(out, "{}", self.line(i))?;
        // Back to where we were.
        queue!(out, crossterm::cursor::MoveToNextLine(up))?;
        out.flush()?;
        Ok(())
    }

    /// Prints lines under the board that `clear_extra` can take away again.
    fn show_extra(&mut self, lines: &[String]) -> Result<()> {
        let mut out = stdout();
        for l in lines {
            writeln!(out, "{l}")?;
        }
        self.extra += lines.len();
        out.flush()?;
        Ok(())
    }

    fn clear_extra(&mut self) -> Result<()> {
        if self.tty && self.extra > 0 {
            let mut out = stdout();
            execute!(
                out,
                MoveToPreviousLine(self.extra as u16),
                Clear(ClearType::FromCursorDown)
            )?;
        }
        self.extra = 0;
        Ok(())
    }
}

/// What the user chose after a failed download.
enum Choice {
    Retry,
    Continue,
    Quit,
}

fn ask(optional: bool) -> Result<Choice> {
    terminal::enable_raw_mode()?;
    let choice = loop {
        match event::read() {
            Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => match k.code {
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => break Choice::Quit,
                KeyCode::Char('r' | 'R') => break Choice::Retry,
                KeyCode::Enter if optional => break Choice::Continue,
                KeyCode::Char('q') | KeyCode::Esc => break Choice::Quit,
                _ => {}
            },
            Ok(_) => {}
            Err(e) => {
                let _ = terminal::disable_raw_mode();
                return Err(e.into());
            }
        }
    };
    terminal::disable_raw_mode()?;
    Ok(choice)
}

fn human_bytes(n: u64) -> String {
    format!("{:.1} MB", n as f64 / 1_048_576.0)
}

/// Downloads one row's files. Returns their paths, or the error message.
fn download_row(
    cache: &download::Cache,
    row_index: usize,
    board: &mut Board,
) -> std::result::Result<Vec<PathBuf>, String> {
    let row = &ROWS[row_index];
    let mut done = Vec::new();
    let mut last_shown = String::new();
    for src in row.files {
        let mut progress = |got: u64, total: Option<u64>| {
            let text = match total {
                Some(t) if t > 0 => format!("downloading {:>3}%", got * 100 / t),
                _ => format!("downloading {}", human_bytes(got)),
            };
            if text != last_shown {
                let _ = board.set(row_index, State::Working(text.clone()));
                last_shown = text;
            }
        };
        progress(0, None);
        done.push(download::fetch(cache, src, &mut progress).map_err(|e| e.0)?);
    }
    Ok(done)
}

fn downloads_dir() -> PathBuf {
    paths::cache_dir().join("downloads")
}

/// `xuexi setup`. Without `update` it does nothing when the dictionary is
/// already complete, and uses downloads kept by an earlier `--keep-downloads`.
/// The downloads are deleted once the dictionary is built, unless `keep`.
pub fn run(update: bool, keep: bool) -> Result<()> {
    let mut health = dict::check(&paths::dictionary_db());
    // The start-up check reads only the first pages; a damaged page further in shows up here.
    if matches!(health, Health::Ready(_)) && !dict::intact(&paths::dictionary_db()) {
        health = Health::Damaged("some of its pages are broken".into());
    }
    let had_dictionary = matches!(health, Health::Ready(_));
    if !update {
        match &health {
            Health::Ready(info) if info.missing.is_empty() => {
                say!(
                    "\n  The dictionary is already set up (built {}). Nothing to download.",
                    date(info.built_at)
                );
                say!("  To download the latest data and rebuild it, run `xuexi setup --update`.\n");
                return Ok(());
            }
            Health::Ready(info) => say!(
                "\n  The dictionary was built without {}. Setup will try to add them now.",
                list(&info.missing)
            ),
            Health::Missing => {}
            other => say!("\n  {} Setup will rebuild it.", other.describe()),
        }
    }
    let tty = stdout().is_terminal() && std::io::stdin().is_terminal();
    let mut board = Board::new(tty);
    board.start()?;
    let cache = download::Cache {
        agent: download::agent(),
        dir: downloads_dir(),
        fresh: update,
    };
    let mut files: Vec<Option<Vec<PathBuf>>> = Vec::new();
    for (i, row) in ROWS.iter().enumerate() {
        let got = loop {
            match download_row(&cache, i, &mut board) {
                Ok(paths) => {
                    board.set(i, State::Done)?;
                    break Some(paths);
                }
                Err(message) => {
                    board.set(i, State::Failed)?;
                    match handle_failure(row, &message, &mut board)? {
                        Choice::Retry => {
                            board.clear_extra()?;
                            continue;
                        }
                        Choice::Continue => {
                            board.clear_extra()?;
                            board.set(i, State::Skipped)?;
                            break None;
                        }
                        Choice::Quit => {
                            let kept = if had_dictionary {
                                " Your dictionary was not changed."
                            } else {
                                ""
                            };
                            let command = if update { "xuexi setup --update" } else { "xuexi setup" };
                            return Err(err(format!(
                                "Setup stopped.{kept}\nRun `{command}` again to resume; finished downloads are kept."
                            )));
                        }
                    }
                }
            }
        };
        files.push(got);
    }

    let index_row = ROWS.len();
    board.set(index_row, State::Working("building".into()))?;
    let take = |i: usize| files[i].clone();
    let [chars, words, hsk] = [take(0), take(1), take(2)].map(|f| f.expect("required rows are present"));
    let inputs = build::Inputs {
        hanzi_characters: chars[0].clone(),
        hanzi_readings: chars[1].clone(),
        hanzi_glosses: chars[2].clone(),
        cedict: words[0].clone(),
        hsk_characters: hsk[0].clone(),
        hsk_words: hsk[1].clone(),
        sentences: take(3).map(|f| [f[0].clone(), f[1].clone(), f[2].clone(), f[3].clone()]),
        strokes: take(4).map(|f| f[0].clone()),
        unihan: take(5).map(|f| [f[0].clone(), f[1].clone()]),
    };
    fs::create_dir_all(paths::data_dir())?;
    let target = paths::dictionary_db();
    let tmp = target.with_extension("db.building");
    let report = match build::build(&inputs, &tmp).and_then(|r| r.check().map(|()| r)) {
        Ok(r) => r,
        Err(e) => {
            board.set(index_row, State::Failed)?;
            let _ = fs::remove_file(&tmp);
            return Err(err(format!(
                "The dictionary could not be built: {e}\nA source may have changed its format. Please report this."
            )));
        }
    };
    // Atomic swap: a running app keeps its open copy, a new one sees the new file.
    fs::rename(&tmp, &target)?;
    board.set(index_row, State::Done)?;

    let fonts_row = index_row + 1;
    let font = has_chinese_font();
    board.set(
        fonts_row,
        if font == Some(false) {
            State::NotFound
        } else {
            State::Found
        },
    )?;
    if keep {
        // Kept for a rebuild without network; only files no source uses any more go.
        remove_stale_downloads();
    } else {
        let _ = fs::remove_dir_all(downloads_dir());
    }

    say!();
    say!("  Your progress file is separate and is never touched by setup.");
    say!(
        "  Ready: {} characters ({} in the standard list), {} entries, {} HSK characters, {} HSK words,\n         {} sentences, {} characters with strokes.",
        thousands(report.characters),
        thousands(report.standard_characters),
        thousands(report.entries),
        thousands(report.hsk_characters),
        thousands(report.hsk_word_rows),
        thousands(report.sentences),
        thousands(report.strokes)
    );
    if let Some(why) = &report.sentences_error {
        say!();
        say!("  Example sentences were left out: Tatoeba's files could not be read ({why}).");
        say!("  Everything else works. Run `xuexi setup --update` later to try again, and please");
        say!("  report it if it keeps happening.");
    }
    if font == Some(false) {
        say!();
        say!("  No Chinese font was found. Install one so 汉字 show up:");
        say!("    Arch: noto-fonts-cjk   Debian, Ubuntu: fonts-noto-cjk   Fedora: google-noto-sans-cjk-fonts");
    }
    say!();
    Ok(())
}

/// Before the full-screen app starts without a usable dictionary: says why and asks whether to
/// run setup now. `Ok(false)` means later.
pub fn offer(health: &Health) -> Result<bool> {
    let mut out = stdout();
    match health {
        Health::Missing => {
            writeln!(out)?;
            print_mark(&mut out)?;
            writeln!(
                out,
                "\n  Welcome to {}. It needs its dictionary before it can start.\n",
                crate::brand::NAME
            )?;
            writeln!(
                out,
                "  Setup downloads about 95 MB of open dictionary data once, so it needs an internet"
            )?;
            writeln!(
                out,
                "  connection, and then builds the dictionary in a few seconds. After that,"
            )?;
            writeln!(out, "  {} works offline.\n", crate::brand::NAME)?;
        }
        other => {
            writeln!(out, "\n  {}\n", other.describe())?;
            writeln!(
                out,
                "  Setup can rebuild it. It downloads the data again (about 95 MB) unless"
            )?;
            writeln!(
                out,
                "  it was kept. Your progress is kept in a separate file and is not touched.\n"
            )?;
        }
    }
    writeln!(out, "   {}  set up now    {}  later", key("Enter"), key("q"))?;
    out.flush()?;
    terminal::enable_raw_mode()?;
    let now = loop {
        match event::read() {
            Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => match k.code {
                KeyCode::Enter => break true,
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => break false,
                KeyCode::Char('q') | KeyCode::Esc => break false,
                _ => {}
            },
            Ok(_) => {}
            Err(e) => {
                let _ = terminal::disable_raw_mode();
                return Err(e.into());
            }
        }
    };
    terminal::disable_raw_mode()?;
    if !now {
        writeln!(out, "\n  Run `xuexi setup` when you are ready.\n")?;
    }
    Ok(now)
}

fn remove_stale_downloads() {
    let current: Vec<String> = ROWS
        .iter()
        .flat_map(|r| r.files.iter())
        .map(|src| download::cached_name(src))
        .collect();
    let Ok(dir) = fs::read_dir(downloads_dir()) else {
        return;
    };
    for entry in dir.flatten() {
        if !current.iter().any(|name| entry.file_name() == name.as_str()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The 学西汉语 mark, indented like the text under it. Its last stroke takes the terminal's own
/// red; without colour it is plain text.
/// Left out when the terminal is too narrow for it, where its rows would wrap.
fn print_mark(out: &mut impl Write) -> Result<()> {
    if terminal::size().is_ok_and(|(w, _)| w < crate::brand::MARK_WIDTH + 2) {
        return Ok(());
    }
    let color = crate::cli::use_color();
    for row in 0..crate::brand::MARK.len() {
        let mut line = String::from("  ");
        for (s, red) in crate::brand::mark_row(row) {
            if red && color {
                line.push_str(&s.dark_red().to_string());
            } else {
                line.push_str(s);
            }
        }
        writeln!(out, "{}", line.trim_end())?;
    }
    Ok(())
}

/// A key name in a prompt: bold, which reads on any background.
fn key(name: &str) -> String {
    if crate::cli::use_color() {
        name.bold().to_string()
    } else {
        name.to_string()
    }
}

/// Unix seconds as a date: "2026-12-13".
fn date(seconds: i64) -> String {
    crate::time::format(seconds).chars().take(10).collect()
}

/// "sentences and strokes", "a, b and c".
fn list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn handle_failure(row: &Row, message: &str, board: &mut Board) -> Result<Choice> {
    let what = capitalize(row.noun);
    let mut lines = vec![
        String::new(),
        format!("  {what} could not be downloaded."),
        String::new(),
    ];
    lines.extend(message.lines().map(|l| format!("  {l}")));
    lines.push(String::new());
    if row.optional {
        lines.push(format!(
            "  Everything else can still be built. You can study without {} now",
            row.noun
        ));
        lines.push("  and add them later by running setup again.".into());
    } else {
        lines.push(format!("  The dictionary cannot be built without {}.", row.noun));
    }
    lines.push(String::new());
    if !board.tty {
        board.show_extra(&lines)?;
        return Ok(if row.optional { Choice::Continue } else { Choice::Quit });
    }
    let keys = if row.optional {
        format!(
            "   {} Retry    {}  continue without {}",
            key("r"),
            key("Enter"),
            row.noun
        )
    } else {
        format!("   {} Retry    {}  quit", key("r"), key("q"))
    };
    lines.push(keys);
    board.show_extra(&lines)?;
    ask(row.optional)
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// `Some(true)` if fontconfig lists a Chinese font, `None` if it cannot tell.
fn has_chinese_font() -> Option<bool> {
    let out = Command::new("fc-list").args([":lang=zh", "family"]).output().ok()?;
    Some(out.status.success() && !out.stdout.trim_ascii().is_empty())
}

/// 12345 → "12,345".
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
