//! One-shot commands: one command, one answer.

use std::io::{IsTerminal, Write, stdout};
use std::path::Path;

use serde_json::json;

use crate::dict::Dict;
use crate::entry::{self, Entry, Filter, level_name};
use crate::error::{Result, err};
use crate::exchange;
use crate::paths;
use crate::progress::{self, Status};
use crate::search::{self, GroupKind, Results};
use crate::setup::thousands;
use crate::strokes;
use crate::text::{fit, pad, width};

/// How many results `search` prints per group by default.
pub const DEFAULT_LIMIT: usize = 10;

/// Colour on a terminal, unless `NO_COLOR` is set (no-color.org). Faint text uses the
/// terminal's dim attribute, not "bright black", which some palettes draw invisible.
pub fn use_color() -> bool {
    stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
}

/// Width available for a line: the terminal's, or 80 when piped
/// (scripts that need every word use `--json`).
fn line_width() -> usize {
    if stdout().is_terminal() {
        crossterm::terminal::size().map_or(80, |(w, _)| usize::from(w))
    } else {
        80
    }
}

/// Rows aligned in columns: hanzi, pinyin, meaning, then a tail (status, level).
pub fn print_rows(rows: &[(Entry, String)]) -> Result<()> {
    let mut out = stdout().lock();
    // The columns fit the longest value up to a cap, so a few long idioms in the full list do not
    // push every line past the window; a longer value keeps one space after it.
    let hz = rows.iter().map(|(e, _)| width(&e.simp)).max().unwrap_or(0).clamp(4, 16) + 2;
    let py = rows
        .iter()
        .map(|(e, _)| width(&e.display))
        .max()
        .unwrap_or(0)
        .clamp(9, 24)
        + 2;
    let cell = |s: &str, w: usize| if width(s) < w { pad(s, w) } else { format!("{s} ") };
    let tail = rows.iter().map(|(_, t)| width(t)).max().unwrap_or(0);
    let meaning_width = line_width().saturating_sub(2 + hz + py + tail + 2).clamp(10, 40);
    let mw = rows
        .iter()
        .map(|(e, _)| width(&fit(&e.gloss, meaning_width)))
        .max()
        .unwrap_or(0)
        + 2;
    for (e, t) in rows {
        let line = format!(
            "  {}{}{}{}",
            cell(&e.simp, hz),
            cell(&e.display, py),
            pad(&fit(&e.gloss, meaning_width), mw),
            t
        );
        writeln!(out, "{}", line.trim_end())?;
    }
    Ok(())
}

fn level_tail(e: &Entry) -> String {
    e.hsk.map(level_name).unwrap_or_default()
}

pub struct SearchArgs {
    pub text: String,
    pub filter: Filter,
    /// `None` shows everything.
    pub limit: Option<usize>,
    pub json: bool,
}

pub fn search(dict: &Dict, args: &SearchArgs) -> Result<()> {
    let res = search::search(dict, &args.text, &args.filter)?;
    if res.query.is_empty() && !args.json {
        return Err(err(
            "There is nothing to search for: type Chinese, pinyin (ni3 hao3) or English.",
        ));
    }
    if args.json {
        return print_json(dict, &res, args);
    }
    if res.groups.is_empty() {
        return print_no_match(&res.query);
    }
    let labels = res.groups.len() > 1 || res.groups[0].kind == GroupKind::WordsInText;
    let mut more = false;
    say!();
    for (i, g) in res.groups.iter().enumerate() {
        if i > 0 {
            say!();
        }
        if g.kind == GroupKind::WordsInText {
            say!("  No entry matches all of it.");
        }
        if labels {
            say!("  {}", g.label);
        }
        if g.hits.is_empty() {
            say!("  No match in HSK {}.", args.filter.describe());
        } else {
            let shown = args.limit.unwrap_or(usize::MAX).min(g.hits.len());
            let rows: Vec<(Entry, String)> = shown_entries(dict, &g.hits, args)?
                .into_iter()
                .map(|e| {
                    let tail = level_tail(&e);
                    (e, tail)
                })
                .collect();
            print_rows(&rows)?;
            if shown < g.hits.len() {
                more = true;
                say!();
                say!("  {} of {} matches.", shown, thousands(g.hits.len()));
            }
        }
        if !g.hidden.is_empty() {
            say!();
            say!("  {}", hidden_note(dict, &g.hidden)?);
        }
    }
    if more {
        say!("  --limit 50   show more      --all   show everything");
        say!("  --hsk 1      one level      --json  for scripts");
    }
    say!();
    Ok(())
}

/// `1 match is hidden by your filter: 爱情 (HSK 4)`
pub fn hidden_note(dict: &Dict, hidden: &[i64]) -> Result<String> {
    let n = hidden.len();
    let examples: Vec<String> = search::load(dict, &hidden[..n.min(3)])?
        .iter()
        .map(|e| match e.hsk {
            Some(l) => format!("{} ({})", e.simp, level_name(l)),
            None => format!("{} (not in HSK)", e.simp),
        })
        .collect();
    let what = if n == 1 {
        "1 match is".to_string()
    } else {
        format!("{} matches are", thousands(n))
    };
    let tail = if n > 3 { ", …" } else { "" };
    Ok(format!("{what} hidden by your filter: {}{tail}", examples.join(", ")))
}

fn print_no_match(query: &str) -> Result<()> {
    say!();
    say!("  No match for “{query}”.");
    say!();
    say!("  Try one of these:");
    say!("    a tone number       ma3");
    say!("    pinyin, no tone     ma");
    say!("    an English word     horse");
    say!("    a character         马");
    say!();
    Ok(())
}

fn entry_json(e: &Entry) -> serde_json::Value {
    json!({
        "hanzi": e.simp,
        "traditional": e.trad,
        "pinyin": e.display,
        "pinyin_numbered": e.pinyin,
        "kind": if e.is_char { "char" } else { "word" },
        "hsk": e.hsk.map(entry::level_short),
        "meaning": e.gloss,
    })
}

/// The first hits, up to the limit, labelled as the filter matched them.
fn shown_entries(dict: &Dict, hits: &[i64], args: &SearchArgs) -> Result<Vec<Entry>> {
    let shown = args.limit.unwrap_or(usize::MAX).min(hits.len());
    let mut entries = search::load(dict, &hits[..shown])?;
    entries.iter_mut().for_each(|e| args.filter.relabel(e));
    Ok(entries)
}

fn print_json(dict: &Dict, res: &Results, args: &SearchArgs) -> Result<()> {
    let mut groups = Vec::new();
    for g in &res.groups {
        {
            let kind = match g.kind {
                GroupKind::Chinese => "chinese",
                GroupKind::Pinyin => "pinyin",
                GroupKind::English => "english",
                GroupKind::WordsInText => "words_in_text",
            };
            groups.push(json!({
                "kind": kind,
                "label": g.label,
                "total": g.hits.len(),
                "hidden_by_filter": g.hidden.len(),
                "results": shown_entries(dict, &g.hits, args)?.iter().map(entry_json).collect::<Vec<_>>(),
            }));
        }
    }
    let doc = json!({ "query": res.query, "groups": groups });
    say!("{}", serde_json::to_string_pretty(&doc)?);
    Ok(())
}

/// `show`: every reading of a character or word.
pub fn show(dict: &Dict, hanzi: &str, status: &dyn Fn(&Entry) -> String) -> Result<()> {
    let text = crate::text::clean(hanzi);
    if text.is_empty() {
        return Err(err("Give a Chinese character or word, such as 学 or 学习."));
    }
    let entries = entry::by_hanzi(dict, &text)?;
    if entries.is_empty() {
        return Err(err(format!(
            "No entry for “{text}”. Try `xuexi search {text}` to find words in it."
        )));
    }
    let mut out = stdout().lock();
    for e in &entries {
        let d = entry::details(dict, e)?;
        let mut head = format!("  {}", e.simp);
        if e.trad != e.simp {
            head.push(' ');
            head.push_str(&e.trad);
        }
        head.push_str("  ");
        head.push_str(&e.display);
        head.push_str("   ");
        let indent = " ".repeat(width(&head));
        let mut lines: Vec<String> = if d.senses.is_empty() {
            d.defs.clone()
        } else {
            d.senses
                .iter()
                .map(|(pos, list)| format!("{pos}: {}", list.join("; ")))
                .collect()
        };
        if lines.is_empty() {
            lines.push("(no definition)".into());
        }
        for (i, l) in lines.iter().enumerate() {
            let prefix = if i == 0 { head.as_str() } else { indent.as_str() };
            writeln!(out, "{prefix}{l}")?;
        }
        let mut facts = Vec::new();
        if let Some(r) = &d.radical {
            facts.push(format!("Radical {r}"));
        }
        if let Some(n) = d.strokes {
            facts.push(format!("{n} strokes"));
        }
        // A character's senses already name their word types.
        if let Some(t) = d.word_type.as_ref().filter(|_| d.senses.is_empty()) {
            facts.push(t.clone());
        }
        if let Some(l) = e.hsk {
            facts.push(level_name(l));
        }
        if !d.measure.is_empty() {
            facts.push(format!("measure words {}", d.measure.join(", ")));
        }
        facts.push(format!("status {}", status(e)));
        writeln!(out, "  {}", facts.join(", "))?;
        writeln!(out)?;
    }
    Ok(())
}

/// `list`: the sorted, filtered list, with statuses.
pub fn list(dict: &Dict, filter: &Filter) -> Result<()> {
    let rows: Vec<(Entry, String)> = if filter.allows_status(Status::New) {
        let entries = entry::list(dict, filter, 0, usize::MAX)?;
        let statuses = progress::statuses(dict, &entries)?;
        entries
            .into_iter()
            .map(|e| {
                let status = statuses.get(&e.id).copied().unwrap_or(Status::New);
                let tail = list_tail(&e, status);
                (e, tail)
            })
            .collect()
    } else {
        // Without `new`, only the few recorded entries can show: start from those.
        let shown: Vec<Status> = entry::STATUSES
            .into_iter()
            .filter(|s| filter.allows_status(*s))
            .collect();
        progress::my_list(dict, &filter.any_status(), &shown)?
            .into_iter()
            .map(|(e, s)| {
                let tail = list_tail(&e, s);
                (e, tail)
            })
            .collect()
    };
    if rows.is_empty() {
        say!("  Nothing matches.");
        return Ok(());
    }
    print_rows(&rows)
}

/// `learning  HSK 1`; new entries show only their level.
fn list_tail(e: &Entry, status: Status) -> String {
    let status = if status == Status::New { "" } else { status.as_str() };
    format!("{status:<10}{}", level_tail(e)).trim_end().to_string()
}

/// `mark`: sets the status of one reading.
pub fn mark(dict: &Dict, hanzi: &str, reading: Option<&str>, status: Status) -> Result<()> {
    let text = crate::text::clean(hanzi);
    let entries = entry::by_hanzi(dict, &text)?;
    if entries.is_empty() {
        return Err(err(format!("No entry for “{text}”.")));
    }
    let chosen = match reading {
        Some(r) => {
            let want = crate::pinyin::numbered_from_marks(r).unwrap_or_else(|| crate::pinyin::normalize(r));
            let want = crate::pinyin::normalize(&want);
            entries
                .iter()
                .find(|e| e.pinyin == want || e.pinyin.replace(' ', "") == want.replace(' ', ""))
                .ok_or_else(|| {
                    let all: Vec<String> = entries.iter().map(|e| e.pinyin.replace(' ', "")).collect();
                    err(format!("{text} has no reading “{r}”. Its readings: {}", all.join(", ")))
                })?
        }
        None => &entries[0],
    };
    progress::set_status(dict, chosen, status, crate::time::now())?;
    let name = if entries.len() > 1 {
        format!("{} ({})", chosen.simp, chosen.display)
    } else {
        chosen.simp.clone()
    };
    say!("  {name} is now {}.", status.as_str());
    if reading.is_none() && entries.len() > 1 {
        let others: Vec<String> = entries[1..].iter().map(|e| e.pinyin.replace(' ', "")).collect();
        say!(
            "  Other readings: {}. Use --pinyin {} to mark one of them.",
            entries[1..]
                .iter()
                .map(|e| e.display.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            others[0]
        );
    }
    Ok(())
}

/// `stats`: totals, then counts by HSK level.
pub fn stats(dict: &Dict) -> Result<()> {
    let [(ck, cl), (wk, wl)] = progress::totals(dict)?;
    let w = [ck, cl, wk, wl].iter().map(|n| thousands(*n).len()).max().unwrap_or(1);
    say!("  Characters  known {:<w$}  learning {}", thousands(ck), thousands(cl));
    say!("  Words       known {:<w$}  learning {}", thousands(wk), thousands(wl));
    for (title, words) in [("Characters", false), ("Words", true)] {
        say!();
        say!("  {title:<12}{:>8}{:>10}{:>10}", "Known", "Learning", "In level");
        for l in progress::level_counts(dict, words)? {
            say!(
                "  {:<12}{:>8}{:>10}{:>10}",
                level_name(l.level),
                thousands(l.known),
                thousands(l.learning),
                thousands(l.in_level)
            );
        }
    }
    Ok(())
}

/// `export`
pub fn export(dict: &Dict, format: exchange::Format, path: &Path) -> Result<()> {
    let out = exchange::export(dict, format, path)?;
    let entries = if out.items == 1 {
        "1 entry".to_string()
    } else {
        format!("{} entries", thousands(out.items))
    };
    say!(
        "  Wrote {entries} and their review history ({} reviews).",
        thousands(out.reviews)
    );
    for f in &out.files {
        say!("  {}", paths::tilde(f));
    }
    Ok(())
}

/// `import`: a preview, then the import unless `dry_run`.
pub fn import(dict: &Dict, path: &Path, dry_run: bool) -> Result<()> {
    if let Some(warning) = exchange::size_warning(path) {
        eprintln!("  {warning}");
    }
    let pre = exchange::preview(dict, path)?;
    let verb = if dry_run { "Would add" } else { "Added" };
    let mut line = format!("  {verb} {}.", plural(pre.reviews_to_add, "review", "reviews"));
    if pre.statuses_to_update > 0 {
        let what = if dry_run { "Would update" } else { "Updated" };
        line.push_str(&format!(
            " {what} {}.",
            plural(pre.statuses_to_update, "status", "statuses")
        ));
    }
    if pre.items_matching > 0 {
        let entries = plural(pre.items_matching, "entry already matches", "entries already match");
        line.push_str(&format!(" {entries}."));
    }
    if pre.reviews_present > 0 {
        let present = plural(pre.reviews_present, "review was", "reviews were");
        line.push_str(&format!(" {present} already present, skipped."));
    }
    if !dry_run {
        exchange::apply(dict, &pre)?;
    }
    say!("{line}");
    if !pre.rejected.is_empty() {
        let n = pre.rejected.len();
        say!(
            "  {} rejected:",
            if n == 1 {
                "1 row".to_string()
            } else {
                format!("{} rows", thousands(n))
            }
        );
        for r in pre.rejected.iter().take(20) {
            say!("    {} line {}: {}", r.file, r.line, r.reason);
        }
        if n > 20 {
            say!("    … and {} more", thousands(n - 20));
        }
    }
    Ok(())
}

/// `1 review`, `2 reviews`.
fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{} {many}", thousands(n))
    }
}

/// One item of `strokes`, in the order it was typed.
struct Slot {
    ch: char,
    kind: Kind,
    /// The column it starts at, set by `layout`.
    x: usize,
}

enum Kind {
    /// A Chinese character, with its strokes when the data has them.
    Han(Option<strokes::Drawing>),
    /// Punctuation, drawn at the characters' size (`strokes::mark`); a mark without a shape there
    /// is printed as typed at the foot of the drawings.
    Mark(Option<Vec<String>>),
    /// A space: an empty gap.
    Space,
}

#[derive(Clone, Copy)]
enum SlotState {
    Waiting,
    Drawing { stroke: usize, t: f32 },
    Done,
}

/// Space from the left edge, between characters, between a character and its marks, and the
/// width of a space.
const MARGIN: usize = 4;
const GAP: usize = 6;
const MARK_GAP: usize = 1;
const SPACE: usize = 8;
/// Lines of one row of characters: a blank, the drawing, a blank, the labels.
const BLOCK: usize = strokes::ROWS + 3;
/// Lines redrawn while animating: the block, two blanks and the note.
const LIVE: usize = BLOCK + 3;

/// `xuexi strokes`: draws the characters of the text one after another, as
/// many to a row as the window fits, with its spaces and punctuation in
/// place. Without a terminal it prints the finished drawings.
pub fn strokes(dict: &Dict, hanzi: &str, speed: strokes::Speed) -> Result<()> {
    let (mut slots, left_out) = split(hanzi);
    if !slots.iter().any(|s| matches!(s.kind, Kind::Han(_))) {
        return Err(err("Give one or more Chinese characters, such as 爱 or 爱好."));
    }
    for slot in &mut slots {
        if let Kind::Han(drawing) = &mut slot.kind {
            *drawing = strokes::load(dict, slot.ch)?;
            if drawing.is_none()
                && let Some(simp) = search::to_simplified(&slot.ch.to_string()).chars().next()
            {
                *drawing = strokes::load(dict, simp)?;
            }
        }
    }
    if !left_out.is_empty() {
        let list: Vec<String> = left_out.iter().map(char::to_string).collect();
        eprintln!(
            "Left out {}: only Chinese characters, spaces and punctuation are drawn.",
            list.join(" ")
        );
    }
    let (w, h) = if stdout().is_terminal() {
        let (w, h) = crossterm::terminal::size()?;
        (usize::from(w), usize::from(h))
    } else {
        (80, 0)
    };
    if w < strokes::COLS {
        return Err(err(format!(
            "The window is {w} columns wide; the stroke drawing needs at least {}.",
            strokes::COLS
        )));
    }
    let rows = layout(slots, MARGIN.min(w - strokes::COLS), w);
    if !stdout().is_terminal() {
        return print_finished(&rows, false);
    }
    if h <= LIVE {
        return print_finished(&rows, use_color());
    }
    animate(&rows, speed)
}

/// The text as slots: Chinese characters, punctuation and spaces, in order. Also returns, once
/// each, the characters left out: letters, digits and anything else that is none of these.
/// Invisible characters are dropped without a word.
fn split(text: &str) -> (Vec<Slot>, Vec<char>) {
    use unicode_normalization::UnicodeNormalization;
    let (mut slots, mut left_out) = (Vec::new(), Vec::new());
    for c in text.chars() {
        let kind = if c.is_whitespace() {
            Kind::Space
        } else if crate::text::is_invisible(c) {
            continue;
        } else {
            // NFKC turns the Kangxi radical ⼈ into 人, and a compatibility ideograph into its usual form.
            let mut nfkc = c.nfkc();
            match (nfkc.next(), nfkc.next()) {
                (Some(han), None) if crate::text::is_han(han) => {
                    slots.push(Slot {
                        ch: han,
                        kind: Kind::Han(None),
                        x: 0,
                    });
                    continue;
                }
                _ if crate::text::is_punctuation(c) && width(&c.to_string()) > 0 => Kind::Mark(strokes::mark(c)),
                _ => {
                    if !left_out.contains(&c) {
                        left_out.push(c);
                    }
                    continue;
                }
            }
        };
        slots.push(Slot { ch: c, kind, x: 0 });
    }
    (slots, left_out)
}

/// Opening marks stay with the character after them; other marks stay with the one before.
fn opens(c: char) -> bool {
    matches!(
        c,
        '(' | '['
            | '{'
            | '（'
            | '［'
            | '｛'
            | '「'
            | '『'
            | '【'
            | '〔'
            | '〈'
            | '《'
            | '〖'
            | '〘'
            | '“'
            | '‘'
            | '｢'
    )
}

fn slot_width(slot: &Slot) -> usize {
    match &slot.kind {
        Kind::Han(_) => strokes::COLS,
        Kind::Mark(Some(shape)) => width(&shape[0]),
        Kind::Mark(None) => width(&slot.ch.to_string()),
        Kind::Space => SPACE,
    }
}

/// Columns from the first slot of a unit (see `layout`) to the end of its last.
fn span(unit: &[Slot]) -> usize {
    unit.iter().map(slot_width).sum::<usize>() + MARK_GAP * unit.len().saturating_sub(1)
}

/// Splits the slots into rows that fit in `width` columns, starting at `margin`, and sets each
/// slot's column. Rows break at spaces or between characters, never between a character and its
/// marks (a comma does not start a row); a row neither starts nor ends with a space.
fn layout(slots: Vec<Slot>, margin: usize, width: usize) -> Vec<Vec<Slot>> {
    // Units that stay on one row: a character with the marks around it, set close to it, or a space.
    let mut units: Vec<Vec<Slot>> = Vec::new();
    let mut unit = Vec::new();
    let mut has_han = false;
    for slot in slots {
        let starts_unit = match slot.kind {
            Kind::Space => true,
            Kind::Han(_) => has_han,
            Kind::Mark(_) => has_han && opens(slot.ch),
        };
        if starts_unit && !unit.is_empty() {
            units.push(std::mem::take(&mut unit));
            has_han = false;
        }
        let space = matches!(slot.kind, Kind::Space);
        has_han |= matches!(slot.kind, Kind::Han(_));
        unit.push(slot);
        if space {
            units.push(std::mem::take(&mut unit));
        }
    }
    if !unit.is_empty() {
        units.push(unit);
    }

    let mut rows = Vec::new();
    let mut row: Vec<Slot> = Vec::new();
    let mut end = margin;
    for unit in units {
        // A unit wider than the window (only in a very narrow one) goes slot by slot.
        let pieces = if margin + span(&unit) <= width {
            vec![unit]
        } else {
            unit.into_iter().map(|s| vec![s]).collect()
        };
        for piece in pieces {
            if !row.is_empty() && end + GAP + span(&piece) > width {
                end_row(&mut rows, std::mem::take(&mut row));
            }
            if row.is_empty() && matches!(piece[0].kind, Kind::Space) {
                continue;
            }
            let mut x = if row.is_empty() { margin } else { end + GAP };
            for mut slot in piece {
                slot.x = x;
                end = x + slot_width(&slot);
                x = end + MARK_GAP;
                row.push(slot);
            }
        }
    }
    end_row(&mut rows, row);
    rows
}

/// Adds the row without its trailing spaces, if anything is left.
fn end_row(rows: &mut Vec<Vec<Slot>>, mut row: Vec<Slot>) {
    while row.last().is_some_and(|s| matches!(s.kind, Kind::Space)) {
        row.pop();
    }
    if !row.is_empty() {
        rows.push(row);
    }
}

fn print_finished(rows: &[Vec<Slot>], color: bool) -> Result<()> {
    let mut out = stdout().lock();
    for row in rows {
        let states = vec![SlotState::Done; row.len()];
        for line in block_lines(row, &states, color) {
            writeln!(out, "{}", line.trim_end())?;
        }
    }
    Ok(())
}

/// Restores the terminal however the animation ends.
struct RawGuard;

impl Drop for RawGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(stdout(), crossterm::cursor::Show);
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

fn animate(rows: &[Vec<Slot>], speed: strokes::Speed) -> Result<()> {
    use crossterm::cursor::MoveToPreviousLine;
    use crossterm::event::{self, Event, KeyCode, KeyModifiers};
    use crossterm::terminal::{Clear, ClearType};
    use std::time::{Duration, Instant};

    crossterm::terminal::enable_raw_mode()?;
    let _guard = RawGuard;
    let mut out = stdout();
    crossterm::queue!(out, crossterm::cursor::Hide)?;
    let note = format!(
        "\r\n\r\n {}",
        if use_color() {
            crossterm::style::Stylize::dim("Ctrl-C stops. The finished drawing stays in your scrollback.").to_string()
        } else {
            "Ctrl-C stops. The finished drawing stays in your scrollback.".to_string()
        }
    );
    let print = |out: &mut std::io::Stdout, lines: &[String], tail: bool, first: bool| -> Result<()> {
        if !first {
            crossterm::queue!(out, MoveToPreviousLine(LIVE as u16))?;
        }
        for line in lines {
            crossterm::queue!(out, Clear(ClearType::UntilNewLine))?;
            write!(out, "{line}\r\n")?;
        }
        if tail {
            crossterm::queue!(out, Clear(ClearType::FromCursorDown))?;
            write!(out, "{note}\r\n")?;
        } else {
            crossterm::queue!(out, Clear(ClearType::FromCursorDown))?;
        }
        out.flush()?;
        Ok(())
    };
    let frame = Duration::from_millis(33);
    for row in rows {
        let mut states = vec![SlotState::Waiting; row.len()];
        print(&mut out, &block_lines(row, &states, use_color()), true, true)?;
        for i in 0..row.len() {
            let Kind::Han(Some(drawing)) = &row[i].kind else {
                states[i] = SlotState::Done;
                continue;
            };
            let n = drawing.strokes.len();
            let (mut stroke, mut t) = (0, 0.0f32);
            let mut last = Instant::now();
            while stroke < n {
                states[i] = SlotState::Drawing { stroke, t: t.min(1.0) };
                print(&mut out, &block_lines(row, &states, use_color()), true, false)?;
                if event::poll(frame)?
                    && let Event::Key(k) = event::read()?
                    && (matches!(k.code, KeyCode::Esc | KeyCode::Char('q'))
                        || (k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL)))
                {
                    // Stop: keep what is drawn, drop the note.
                    crossterm::queue!(out, MoveToPreviousLine(LIVE as u16))?;
                    return print(&mut out, &block_lines(row, &states, use_color()), false, true);
                }
                let now = Instant::now();
                t += now.duration_since(last).as_secs_f32() / speed.seconds();
                last = now;
                let pause = if stroke + 1 == n { 1.0 } else { strokes::PAUSE };
                if t >= 1.0 + pause {
                    stroke += 1;
                    t = 0.0;
                }
            }
            states[i] = SlotState::Done;
        }
        // The finished row replaces the live region; the next row starts below it.
        crossterm::queue!(out, MoveToPreviousLine(LIVE as u16))?;
        print(&mut out, &block_lines(row, &states, use_color()), false, true)?;
    }
    Ok(())
}

/// The lines of one row of characters: a blank, 16 drawing rows, a blank
/// and the labels.
fn block_lines(row: &[Slot], states: &[SlotState], color: bool) -> Vec<String> {
    use crossterm::style::Stylize;
    let paint = |s: &str, layer: strokes::Layer| -> String {
        if !color {
            return s.to_string();
        }
        match layer {
            strokes::Layer::Outline => s.dim().to_string(),
            strokes::Layer::Drawn => s.to_string(),
            strokes::Layer::Current => s.dark_yellow().to_string(),
        }
    };
    let dim = |s: &str| {
        if color { s.dim().to_string() } else { s.to_string() }
    };
    let mut lines = vec![String::new(); BLOCK];
    let mut used = [0usize; BLOCK];
    // Writes `text`, `w` cells wide, on line `i` at column `x`.
    let mut put = |i: usize, x: usize, text: &str, w: usize| {
        lines[i].push_str(&" ".repeat(x.saturating_sub(used[i])));
        lines[i].push_str(text);
        used[i] = x + w;
    };
    for (slot, state) in row.iter().zip(states) {
        let x = slot.x;
        let drawing = match &slot.kind {
            Kind::Space => continue,
            Kind::Mark(Some(shape)) => {
                // Shown faintly until the drawing reaches it, like a character's outline.
                let layer = match state {
                    SlotState::Waiting => strokes::Layer::Outline,
                    _ => strokes::Layer::Drawn,
                };
                for (r, line) in shape.iter().enumerate() {
                    put(1 + r, x, &paint(line, layer), width(line));
                }
                continue;
            }
            Kind::Mark(None) => {
                // On the drawings' bottom row, where it sits in printed text.
                let ch = slot.ch.to_string();
                let text = match state {
                    SlotState::Waiting => dim(&ch),
                    _ => ch.clone(),
                };
                put(strokes::ROWS, x, &text, width(&ch));
                continue;
            }
            Kind::Han(drawing) => drawing,
        };
        let cells = drawing.as_ref().map(|d| match *state {
            SlotState::Waiting => d.cells(0, 0.0, true),
            SlotState::Drawing { stroke, t } => d.cells(stroke, t, true),
            SlotState::Done => d.cells(d.strokes.len(), 0.0, false),
        });
        if let Some(cells) = cells {
            for (r, cell_row) in cells.iter().enumerate() {
                let mut text = String::new();
                for cell in cell_row {
                    match cell {
                        Some((c, layer)) => text.push_str(&paint(&c.to_string(), *layer)),
                        None => text.push(' '),
                    }
                }
                put(1 + r, x, &text, strokes::COLS);
            }
        }
        let n = drawing.as_ref().map_or(0, |d| d.strokes.len());
        let ch = slot.ch.to_string();
        let (plain, text) = match (*state, drawing) {
            (_, None) => {
                let plain = format!("{ch}  no stroke data");
                (plain.clone(), dim(&plain))
            }
            (SlotState::Drawing { stroke, .. }, Some(_)) => {
                let what = format!("stroke {} of {n}", stroke + 1);
                let painted = if color {
                    what.clone().dark_yellow().bold().to_string()
                } else {
                    what.clone()
                };
                (format!("{ch}  {what}"), format!("{ch}  {painted}"))
            }
            (SlotState::Done, Some(_)) if color => {
                let plain = format!("{ch}  done, {n} strokes");
                (plain.clone(), dim(&plain))
            }
            (SlotState::Done, Some(_)) => {
                let plain = format!("{ch}  {n} strokes");
                (plain.clone(), plain)
            }
            (SlotState::Waiting, Some(_)) => (ch.clone(), dim(&ch)),
        };
        put(BLOCK - 1, x + 10, &text, width(&plain));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(slots: &[Slot]) -> String {
        slots
            .iter()
            .map(|s| match s.kind {
                Kind::Han(_) => s.ch,
                Kind::Mark(_) => '.',
                Kind::Space => '_',
            })
            .collect()
    }

    #[test]
    fn split_keeps_characters_spaces_and_punctuation() {
        // 猫狗 is no dictionary word: each character counts on its own.
        let (slots, left_out) = split("猫狗，你 ⼈好？ ab\u{200B}a1");
        assert_eq!(kinds(&slots), "猫狗.你_人好._");
        assert_eq!(left_out, vec!['a', 'b', '1']);
        assert_eq!(slots[2].ch, '，', "punctuation is kept as typed");
    }

    #[test]
    fn rows_fill_the_width() {
        let row_lens =
            |text: &str, w: usize| -> Vec<usize> { layout(split(text).0, MARGIN, w).iter().map(Vec::len).collect() };
        // 4 + 32 + (6 + 32) × n: three fit in 112 columns, two in 111.
        assert_eq!(row_lens("你好吗", 112), vec![3]);
        assert_eq!(row_lens("你好吗", 111), vec![2, 1]);
        assert_eq!(row_lens("你好吗你好吗", 200), vec![5, 1]);
    }

    #[test]
    fn marks_stay_with_their_character_and_rows_trim_spaces() {
        // 你好， needs 4 + 32 + 6 + 32 + 1 + 4 = 79 columns: the comma, drawn 4 wide, takes 好 to
        // the next row instead of starting one.
        let rows = layout(split("你好，「吗」").0, MARGIN, 78);
        assert_eq!(
            rows.iter().map(|r| kinds(r)).collect::<Vec<_>>(),
            vec!["你", "好.", ".吗."]
        );
        assert_eq!(
            (rows[1][0].x, rows[1][1].x),
            (MARGIN, MARGIN + strokes::COLS + MARK_GAP)
        );
        assert_eq!(kinds(&layout(split("你好，").0, MARGIN, 79)[0]), "你好.");
        // The space that would start the second row is dropped, and so is a trailing one.
        let rows = layout(split("你好 吗 ").0, MARGIN, 80);
        assert_eq!(rows.iter().map(|r| kinds(r)).collect::<Vec<_>>(), vec!["你好", "吗"]);
        let rows = layout(split("你 吗").0, MARGIN, 200);
        assert_eq!(kinds(&rows[0]), "你_吗");
        assert_eq!(rows[0][2].x, MARGIN + strokes::COLS + GAP + SPACE + GAP);
    }
}
