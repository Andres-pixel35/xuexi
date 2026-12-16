//! Turns the downloaded files into `dictionary.db`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use bzip2::read::MultiBzDecoder;
use ferrous_opencc::OpenCC;
use ferrous_opencc::config::BuiltinConfig;
use flate2::read::GzDecoder;
use rusqlite::{Connection, params};
use unicode_normalization::UnicodeNormalization;

use crate::dict::SCHEMA;
use crate::error::{Context, Result, err};
use crate::pinyin;
use crate::text::{is_han, is_invisible};

/// The downloaded files. Sentences, strokes and radicals are optional.
pub struct Inputs {
    pub hanzi_characters: PathBuf,
    pub hanzi_readings: PathBuf,
    pub hanzi_glosses: PathBuf,
    pub cedict: PathBuf,
    pub hsk_characters: PathBuf,
    pub hsk_words: PathBuf,
    /// Tatoeba: Chinese sentences, links, English sentences, transcriptions.
    pub sentences: Option<[PathBuf; 4]>,
    pub strokes: Option<PathBuf>,
    pub unihan: Option<[PathBuf; 2]>,
}

/// Counts to check the build against the sources.
#[derive(Debug, Default)]
pub struct Report {
    /// hanzidict's characters (the General Standard list).
    pub standard_characters: usize,
    pub characters: usize,
    pub entries: usize,
    pub hsk_characters: usize,
    pub hsk_word_rows: usize,
    pub hsk_words_without_cedict: usize,
    /// HSK words not in CC-CEDICT whose pinyin cannot be read.
    pub hsk_words_skipped: usize,
    pub sentences: usize,
    /// Why the sentences were left out although they were downloaded, if they were.
    pub sentences_error: Option<String>,
    pub strokes: usize,
    pub strokes_read: bool,
    pub radicals_from_unihan: usize,
}

impl Report {
    /// Catches a source that changed its format and was read as near-empty.
    pub fn check(&self) -> Result<()> {
        let checks = [
            (self.standard_characters, 8_000, "characters in hanzidict"),
            (self.entries, 100_000, "dictionary entries"),
            (self.hsk_characters, 3_000, "HSK characters"),
            (self.hsk_word_rows, 10_000, "HSK words"),
        ];
        for (got, min, what) in checks {
            if got < min {
                return Err(err(format!("only {got} {what}; the file format may have changed")));
            }
        }
        if self.strokes_read && self.strokes < 9_000 {
            return Err(err(format!(
                "only {} stroke drawings; the file format may have changed",
                self.strokes
            )));
        }
        Ok(())
    }
}

#[derive(Default)]
struct Entry {
    simp: String,
    trad: Vec<String>,
    /// Identity form, `ai4 ren5`.
    pinyin: String,
    /// Reading as CC-CEDICT writes it, for display (keeps capitals).
    shown: String,
    defs: Vec<String>,
    /// Definitions of the capitalised (proper noun) reading, listed last.
    proper_defs: Vec<String>,
    measure: Vec<String>,
    hsk_char: Option<u8>,
    hsk_word: Option<u8>,
    word_types: Vec<&'static str>,
}

struct CharInfo {
    radical: String,
    strokes: Option<u32>,
}

struct Sense {
    pinyin: String,
    pos: String,
    en: String,
    main: bool,
}

#[derive(Default)]
struct Data {
    entries: Vec<Entry>,
    index: HashMap<(String, String), usize>,
    by_simp: HashMap<String, Vec<usize>>,
    chars: BTreeMap<String, CharInfo>,
    readings: Vec<(String, String)>,
    senses: Vec<(String, Sense)>,
    hsk_chars: HashMap<String, u8>,
    standard_characters: usize,
}

impl Data {
    fn entry(&mut self, simp: &str, pinyin: &str) -> &mut Entry {
        let key = (simp.to_string(), pinyin.to_string());
        let id = match self.index.get(&key) {
            Some(&id) => id,
            None => {
                let id = self.entries.len();
                self.entries.push(Entry {
                    simp: simp.into(),
                    pinyin: pinyin.into(),
                    ..Default::default()
                });
                self.index.insert(key, id);
                self.by_simp.entry(simp.to_string()).or_default().push(id);
                id
            }
        };
        &mut self.entries[id]
    }
}

pub fn build(inputs: &Inputs, out: &Path) -> Result<Report> {
    let mut data = Data::default();
    let mut report = Report::default();
    read_cedict(&inputs.cedict, &mut data).context("CC-CEDICT")?;
    read_hanzidict(inputs, &mut data).context("hanzidict")?;
    if let Some([zip, radicals]) = &inputs.unihan {
        report.radicals_from_unihan = read_unihan(zip, radicals, &mut data).context("Unihan")?;
    }
    read_hsk(inputs, &mut data, &mut report).context("HSK list")?;
    report.standard_characters = data.standard_characters;
    report.characters = data.chars.len();
    report.entries = data.entries.len();

    if out.exists() {
        std::fs::remove_file(out)?;
    }
    let mut db = Connection::open(out)?;
    db.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;")?;
    db.execute_batch(SCHEMA)?;
    let mut tx = db.transaction()?;
    write_entries(&tx, &data)?;
    if let Some(files) = &inputs.sentences {
        // Tatoeba's export is not pinned to a version, so it can change without warning. If it
        // cannot be read, the dictionary is built without sentences rather than not at all, and
        // says so (`has_sentences` 0), so a later setup tries again.
        let sp = tx.savepoint()?;
        match write_sentences(&sp, files) {
            Ok(n) if n >= MIN_SENTENCES => {
                sp.commit()?;
                report.sentences = n;
            }
            Ok(n) => report.sentences_error = Some(format!("only {n} sentences could be read")),
            Err(e) => report.sentences_error = Some(e.to_string()),
        }
    }
    if let Some(path) = &inputs.strokes {
        report.strokes = write_strokes(&tx, path).context("Make Me a Hanzi")?;
        report.strokes_read = true;
    }
    let meta = [
        ("schema_version", crate::dict::SCHEMA_VERSION.to_string()),
        ("built_at", crate::time::now().to_string()),
        (
            "has_sentences",
            ((inputs.sentences.is_some() && report.sentences_error.is_none()) as u8).to_string(),
        ),
        ("has_strokes", (inputs.strokes.is_some() as u8).to_string()),
        ("has_radicals", (inputs.unihan.is_some() as u8).to_string()),
    ];
    for (k, v) in meta {
        tx.execute("INSERT INTO meta (key, value) VALUES (?1, ?2)", params![k, v])?;
    }
    strip_unsafe_text(&tx)?;
    tx.commit()?;
    db.execute_batch("INSERT INTO entries_fts(entries_fts) VALUES ('rebuild'); ANALYZE; VACUUM;")?;
    Ok(report)
}

/// Removes control and bidi-override characters (`text::is_unsafe`) from every text column, so
/// nothing a source contains can reach the terminal as a command. Tatoeba sentences, for one,
/// are written by anyone. Stroke data is JSON that is parsed, not shown, so it is left alone.
fn strip_unsafe_text(tx: &rusqlite::Transaction) -> Result<()> {
    let tables: Vec<String> = tx
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT IN ('meta', 'strokes') AND name NOT LIKE 'entries_fts%'")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for table in tables {
        let columns: Vec<String> = tx
            .prepare(&format!(
                "SELECT name FROM pragma_table_info('{table}') WHERE type = 'TEXT'"
            ))?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let codes: Vec<String> = crate::text::unsafe_chars().map(|c| (c as u32).to_string()).collect();
        // GLOB with a character class finds the few rows that need it; replace() then cleans them.
        let any = format!("'*[' || char({}) || ']*'", codes.join(", "));
        for col in columns {
            let col = format!("\"{col}\"");
            let mut expr = col.clone();
            for code in &codes {
                expr = format!("replace({expr}, char({code}), '')");
            }
            tx.execute(
                &format!("UPDATE \"{table}\" SET {col} = {expr} WHERE {col} GLOB {any}"),
                [],
            )?;
        }
    }
    Ok(())
}

/// The most any compressed download may unpack to. The largest real one, Tatoeba's English
/// sentences, is a few hundred MB; this stops a hostile or broken file from filling memory.
const MAX_UNPACKED: u64 = 2 * 1024 * 1024 * 1024;

fn read_cedict(path: &Path, data: &mut Data) -> Result<()> {
    let reader = BufReader::new(GzDecoder::new(File::open(path)?).take(MAX_UNPACKED));
    for line in reader.lines() {
        let line = line?;
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let Some((trad, simp, reading, defs)) = parse_cedict_line(&line) else {
            return Err(err(format!("unexpected line format: {line}")));
        };
        let proper = reading.starts_with(|c: char| c.is_ascii_uppercase());
        let norm = pinyin::normalize(reading);
        let e = data.entry(simp, &norm);
        if !e.trad.iter().any(|t| t == trad) {
            e.trad.push(trad.to_string());
        }
        if e.shown.is_empty() || (!proper && e.shown.starts_with(|c: char| c.is_ascii_uppercase())) {
            e.shown = reading.to_string();
        }
        for def in defs.split('/').map(str::trim).filter(|d| !d.is_empty()) {
            if let Some(cl) = def.strip_prefix("CL:") {
                for m in cl.split(',').filter_map(measure_word) {
                    if !e.measure.contains(&m) {
                        e.measure.push(m);
                    }
                }
            } else {
                let def = tidy_def(def);
                if def.is_empty() {
                    continue;
                }
                if proper {
                    e.proper_defs.push(def)
                } else {
                    e.defs.push(def)
                }
            }
        }
    }
    Ok(())
}

/// `傳統 传统 [chuan2 tong3] /tradition/` into its four parts.
fn parse_cedict_line(line: &str) -> Option<(&str, &str, &str, &str)> {
    let (trad, rest) = line.split_once(' ')?;
    let (simp, rest) = rest.split_once(' ')?;
    let (reading, rest) = rest.strip_prefix('[')?.split_once(']')?;
    Some((trad, simp, reading, rest.trim()))
}

/// Makes a CC-CEDICT definition readable: cross-references such as
/// `一點|一点[yi1 dian3]` become `一点`, and an inline `(CL:所[suo3])` goes.
pub fn tidy_def(def: &str) -> String {
    let mut out = String::with_capacity(def.len());
    let mut rest = def;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']').map(|c| open + c) else {
            break;
        };
        let before = &rest[..open];
        // The reference word ends just before `[`; keep only its simplified half.
        let word_start = before
            .rfind(|c: char| !(crate::text::is_han(c) || c == '|' || c == '·'))
            .map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8));
        let word = &before[word_start..];
        out.push_str(&before[..word_start]);
        out.push_str(word.rsplit('|').next().unwrap_or(word));
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    // Drop `(CL:…)` notes; measure words are listed on their own.
    while let Some(start) = out.find("(CL:") {
        let end = out[start..].find(')').map_or(out.len(), |e| start + e + 1);
        out.replace_range(start..end, "");
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `個|个[ge4]` into `个 gè`.
fn measure_word(raw: &str) -> Option<String> {
    let (hanzi, reading) = raw.trim().split_once('[')?;
    let simp = hanzi.rsplit('|').next()?;
    Some(format!("{simp} {}", pinyin::display(reading.strip_suffix(']')?)))
}

fn csv_reader(path: &Path) -> Result<csv::Reader<File>> {
    Ok(csv::ReaderBuilder::new().has_headers(true).from_path(path)?)
}

/// Column positions by header name, so a reordered file still reads right
/// and a changed one fails with a clear message.
fn columns<const N: usize>(rdr: &mut csv::Reader<File>, names: [&str; N]) -> Result<[usize; N]> {
    let headers = rdr.headers()?.clone();
    let mut out = [0; N];
    for (slot, name) in out.iter_mut().zip(names) {
        *slot = headers
            .iter()
            .position(|h| h.trim_start_matches('\u{FEFF}') == name)
            .ok_or_else(|| err(format!("column {name} is missing; the file format may have changed")))?;
    }
    Ok(out)
}

/// hanzidict writes `ü` and sometimes odd marks (`m̀5`); keep plain readings.
fn hanzidict_reading(raw: &str) -> Option<String> {
    let r = raw.trim().replace('ü', "v");
    let ok = r.len() >= 2
        && r[..r.len() - 1].bytes().all(|b| b.is_ascii_lowercase())
        && matches!(r.as_bytes()[r.len() - 1], b'1'..=b'5');
    ok.then_some(r)
}

fn read_hanzidict(inputs: &Inputs, data: &mut Data) -> Result<()> {
    let mut rdr = csv_reader(&inputs.hanzi_characters)?;
    let [c_char, c_rad, c_strokes] = columns(&mut rdr, ["char", "radical", "total_strokes"])?;
    for row in rdr.records() {
        let row = row?;
        data.chars.insert(
            row[c_char].to_string(),
            CharInfo {
                radical: row[c_rad].to_string(),
                strokes: row[c_strokes].parse().ok(),
            },
        );
    }
    data.standard_characters = data.chars.len();

    let mut rdr = csv_reader(&inputs.hanzi_readings)?;
    let [c_char, c_py] = columns(&mut rdr, ["char", "pinyin_numeric"])?;
    let mut readings: HashMap<String, Vec<String>> = HashMap::new();
    for row in rdr.records() {
        let row = row?;
        if let Some(r) = hanzidict_reading(&row[c_py]) {
            data.readings.push((row[c_char].to_string(), r.clone()));
            readings.entry(row[c_char].to_string()).or_default().push(r);
        }
    }

    let mut rdr = csv_reader(&inputs.hanzi_glosses)?;
    let [c_char, c_py, c_pos, c_en, c_src] =
        columns(&mut rdr, ["char", "pinyin_numeric", "pos_en", "content_en", "source"])?;
    for row in rdr.records() {
        let row = row?;
        let (Some(py), en) = (hanzidict_reading(&row[c_py]), row[c_en].trim()) else {
            continue;
        };
        if en.is_empty() {
            continue;
        }
        let sense = Sense {
            pinyin: py,
            pos: row[c_pos].to_string(),
            en: en.to_string(),
            main: &row[c_src] == "HanziDict",
        };
        data.senses.push((row[c_char].to_string(), sense));
    }

    // A character CC-CEDICT does not list gets entries from its hanzidict readings.
    let chars: Vec<String> = data.chars.keys().cloned().collect();
    for ch in chars {
        if data.by_simp.contains_key(&ch) {
            continue;
        }
        for r in readings.get(&ch).into_iter().flatten() {
            let e = data.entry(&ch, r);
            if e.shown.is_empty() {
                e.shown = r.clone();
            }
        }
    }
    Ok(())
}

fn read_unihan(zip_path: &Path, radicals_path: &Path, data: &mut Data) -> Result<usize> {
    // `120'; 2E8E; 7E9F`: radical number, radical form, unified ideograph.
    let mut radical_chars: HashMap<String, char> = HashMap::new();
    for line in std::fs::read_to_string(radicals_path)?.lines() {
        let fields: Vec<&str> = line.split(';').map(str::trim).collect();
        if line.starts_with('#') || fields.len() != 3 {
            continue;
        }
        if let Some(c) = u32::from_str_radix(fields[2], 16).ok().and_then(char::from_u32) {
            radical_chars.insert(fields[0].to_string(), c);
        }
    }

    let mut zip = zip::ZipArchive::new(File::open(zip_path)?)?;
    let mut text = String::new();
    zip.by_name("Unihan_IRGSources.txt")?
        .take(MAX_UNPACKED)
        .read_to_string(&mut text)?;
    let mut rs: HashMap<char, String> = HashMap::new();
    let mut strokes: HashMap<char, u32> = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split('\t');
        let (Some(cp), Some(field), Some(value)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let Some(c) = cp
            .strip_prefix("U+")
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .and_then(char::from_u32)
        else {
            continue;
        };
        let first = value.split_whitespace().next().unwrap_or("");
        match field {
            "kRSUnicode" => {
                rs.insert(c, first.split('.').next().unwrap_or("").to_string());
            }
            "kTotalStrokes" => {
                if let Ok(n) = first.parse() {
                    strokes.insert(c, n);
                }
            }
            _ => {}
        }
    }

    // Fill the radicals hanzidict lacks, and add characters only CC-CEDICT has.
    let mut filled = 0;
    let single: Vec<String> = data.by_simp.keys().filter(|s| is_single_han(s)).cloned().collect();
    for ch in single {
        data.chars.entry(ch).or_insert(CharInfo {
            radical: String::new(),
            strokes: None,
        });
    }
    for (ch, info) in data.chars.iter_mut() {
        let c = ch.chars().next().unwrap_or(' ');
        if info.radical.is_empty()
            && let Some(rad) = rs.get(&c).and_then(|r| radical_chars.get(r))
        {
            info.radical = rad.to_string();
            filled += 1;
        }
        if info.strokes.is_none() {
            info.strokes = strokes.get(&c).copied();
        }
    }
    Ok(filled)
}

fn is_single_han(s: &str) -> bool {
    let mut it = s.chars();
    matches!((it.next(), it.next()), (Some(c), None) if is_han(c))
}

/// `一级`, `七-九级`, `四级（五级）`: the first level, 7 for 7-9.
fn hsk_level(raw: &str) -> Option<u8> {
    let first = raw.split('（').next()?.trim();
    Some(match first {
        "一级" => 1,
        "二级" => 2,
        "三级" => 3,
        "四级" => 4,
        "五级" => 5,
        "六级" => 6,
        "七-九级" => 7,
        _ => return None,
    })
}

fn word_type(abbr: &str) -> Option<&'static str> {
    Some(match abbr.trim().trim_matches(['（', '）', '(', ')']) {
        "名" => "noun",
        "动" => "verb",
        "形" => "adjective",
        "副" => "adverb",
        "量" => "measure word",
        "连" => "conjunction",
        "代" => "pronoun",
        "介" => "preposition",
        "助" => "particle",
        "数" => "numeral",
        "后缀" => "suffix",
        "前缀" => "prefix",
        "数量" => "numeral and measure word",
        "叹" => "interjection",
        "拟声" => "onomatopoeia",
        _ => return None,
    })
}

/// Letters of marked pinyin without tones or separators: `yìqǐ` → `yiqi`.
fn plain_letters(marked: &str) -> String {
    marked
        .nfd()
        .filter_map(|c| match c {
            'a'..='z' => Some(c),
            'A'..='Z' => Some(c.to_ascii_lowercase()),
            '\u{308}' => Some('#'), // the dots of ü
            _ => None,
        })
        .collect::<String>()
        .replace("u#", "v")
        .replace('#', "")
}

fn read_hsk(inputs: &Inputs, data: &mut Data, report: &mut Report) -> Result<()> {
    let mut rdr = csv_reader(&inputs.hsk_characters)?;
    let [c_level, c_char] = columns(&mut rdr, ["级别", "汉字"])?;
    for row in rdr.records() {
        let row = row?;
        let level = hsk_level(&row[c_level]).ok_or_else(|| err(format!("unknown level {}", &row[c_level])))?;
        data.hsk_chars.insert(row[c_char].to_string(), level);
    }
    report.hsk_characters = data.hsk_chars.len();
    for (ch, level) in &data.hsk_chars {
        for &id in data.by_simp.get(ch).into_iter().flatten() {
            data.entries[id].hsk_char = Some(*level);
        }
    }

    let mut rdr = csv_reader(&inputs.hsk_words)?;
    let [c_level, c_word, c_py, c_type] = columns(&mut rdr, ["级别", "词语", "拼音", "词性"])?;
    for row in rdr.records() {
        let row = row?;
        report.hsk_word_rows += 1;
        let level = hsk_level(&row[c_level]).ok_or_else(|| err(format!("unknown level {}", &row[c_level])))?;
        // 本1 and 本2 are two senses of one word.
        let word = row[c_word].trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
        let types: Vec<&'static str> = row[c_type].split('、').filter_map(word_type).collect();
        let id = match match_hsk_word(data, &word, &row[c_py]) {
            Some(id) => id,
            None => {
                report.hsk_words_without_cedict += 1;
                let Some(reading) = row[c_py].split('/').next().and_then(pinyin::numbered_from_marks) else {
                    report.hsk_words_skipped += 1;
                    continue;
                };
                let e = data.entry(&word, &reading);
                if e.shown.is_empty() {
                    e.shown = reading.clone();
                }
                data.index[&(word.clone(), reading)]
            }
        };
        let e = &mut data.entries[id];
        e.hsk_word = Some(e.hsk_word.map_or(level, |l| l.min(level)));
        for t in types {
            if !e.word_types.contains(&t) {
                e.word_types.push(t);
            }
        }
    }
    Ok(())
}

/// Finds the CC-CEDICT reading an HSK word refers to. The HSK list writes
/// spoken tone changes (一起 as yìqǐ), so letters are compared without tones;
/// an exact tone match, then a common (not proper noun) reading, wins a tie.
/// `None` when CC-CEDICT does not have the word at all.
fn match_hsk_word(data: &Data, word: &str, hsk_pinyin: &str) -> Option<usize> {
    let candidates = data.by_simp.get(word)?;
    let alternatives: Vec<&str> = hsk_pinyin.split('/').collect();
    let numbered: HashSet<String> = alternatives
        .iter()
        .filter_map(|a| pinyin::numbered_from_marks(a))
        .collect();
    let letters: HashSet<String> = alternatives.iter().map(|a| plain_letters(a)).collect();
    let score = |id: &usize| {
        let e = &data.entries[*id];
        let same_letters = letters.contains(&pinyin::toneless(&e.pinyin).replace(' ', ""));
        let same_tones = numbered.contains(&e.pinyin);
        let common = !e.defs.is_empty();
        (same_letters, same_tones, common)
    };
    // With no letter match (嗯: HSK ǹg, CC-CEDICT en4) the level still
    // belongs to the word's spelling, so the best other reading takes it.
    candidates.iter().max_by_key(|id| score(id)).copied()
}

/// The short meaning shown in lists. For a character, hanzidict's first
/// sense, preferring one of the word type the HSK list gives (书 is a noun:
/// `book`, not `to write`).
fn gloss(e: &Entry, main_senses: &[&Sense]) -> String {
    let typed = main_senses
        .iter()
        .find(|s| e.word_types.first().is_some_and(|t| *t == s.pos));
    if let Some(s) = typed.or(main_senses.first()) {
        return s.en.clone();
    }
    let all: Vec<&String> = e.defs.iter().chain(&e.proper_defs).collect();
    let pick = all.iter().find(|d| !weak(d)).or(all.first());
    pick.map(|d| strip_leading_notes(d)).unwrap_or_default()
}

/// A definition that only points elsewhere or names a use: `variant of 爱`,
/// `used in proper names`, `surname Lu`.
fn weak(def: &str) -> bool {
    let d = def.to_lowercase();
    [
        "variant of",
        "old variant of",
        "see ",
        "used in ",
        "surname ",
        "erhua variant",
        "japanese variant",
    ]
    .iter()
    .any(|p| d.starts_with(p))
}

/// Drops leading notes such as `(bound form)` or `(literary)`, but keeps a
/// parenthesis that is part of the meaning, as in `(in) the same place`.
pub fn strip_leading_notes(def: &str) -> String {
    const TAGS: [&str; 12] = [
        "literary",
        "coll",
        "colloquial",
        "dialect",
        "slang",
        "archaic",
        "old",
        "honorific",
        "polite",
        "humble",
        "formal",
        "figuratively",
    ];
    let mut s = def.trim();
    while s.starts_with('(') {
        let Some(end) = s.find(')') else { break };
        let note = &s[1..end];
        let is_note = note.contains(' ') || note.ends_with('.') || TAGS.contains(&note);
        if !is_note || end + 1 >= s.len() {
            break;
        }
        s = s[end + 1..].trim_start();
    }
    s.to_string()
}

/// The meanings in a definition, normalised for an exact English match:
/// split at `;` and `/`, notes dropped, lower case, and `to drink` also as `drink`.
pub fn meaning_terms(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for seg in text.lines().flat_map(|l| l.split([';', '/'])) {
        let seg = strip_leading_notes(seg).to_lowercase();
        let seg = seg.trim();
        if seg.is_empty() || seg.len() > 40 {
            continue;
        }
        if let Some(rest) = seg.strip_prefix("to ") {
            out.push(rest.to_string());
        }
        out.push(seg.to_string());
    }
    out
}

fn write_entries(tx: &rusqlite::Transaction, data: &Data) -> Result<()> {
    let mut senses_by_char: HashMap<&str, Vec<&Sense>> = HashMap::new();
    for (ch, s) in &data.senses {
        senses_by_char.entry(ch.as_str()).or_default().push(s);
    }
    let mut stmt = tx.prepare(
        "INSERT INTO entries (id, simp, trad, pinyin, display, toneless, sort_key, kind, len, hsk_char, hsk_word, hsk,
                              word_type, gloss, defs, measure, english)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
    )?;
    let mut meta = tx.prepare("INSERT INTO entry_meta (id, kind, hsk_char, hsk_word) VALUES (?1, ?2, ?3, ?4)")?;
    let mut meaning = tx.prepare("INSERT INTO meanings (term, id) VALUES (?1, ?2)")?;
    // Ids follow the default ranking: lower HSK level, shorter word, the
    // reading HSK teaches as a word, a reading with a real meaning before one
    // that only points elsewhere, then pinyin order. A list of ids in id order
    // is then already ranked. A character's level covers all its readings, so
    // without the last two keys 行 háng would come before 行 xíng (HSK word)
    // and 绿 lù (in names) before 绿 lǜ (green).
    // (level, length, word level, only points elsewhere, sort key)
    type Rank = (u8, usize, u8, bool, String);
    let mut order: Vec<(Rank, &Entry)> = data
        .entries
        .iter()
        .map(|e| {
            let hsk = [e.hsk_char, e.hsk_word].into_iter().flatten().min().unwrap_or(99);
            let word = e.hsk_word.unwrap_or(99);
            let pointer = e.defs.iter().all(|d| weak(d));
            (
                (hsk, e.simp.chars().count(), word, pointer, pinyin::sort_key(&e.pinyin)),
                e,
            )
        })
        .collect();
    order.sort_by(|a, b| (&a.0, &a.1.simp).cmp(&(&b.0, &b.1.simp)));
    for (index, ((hsk, len, _, _, sort_key), e)) in order.into_iter().enumerate() {
        let id = index as i64 + 1;
        let kind = if is_single_han(&e.simp) { 1 } else { 2 };
        let main: Vec<&Sense> = if kind == 1 {
            senses_by_char
                .get(e.simp.as_str())
                .into_iter()
                .flatten()
                .filter(|s| s.main && s.pinyin == e.pinyin)
                .copied()
                .collect()
        } else {
            Vec::new()
        };
        let defs: Vec<&String> = e.defs.iter().chain(&e.proper_defs).collect();
        let mut english: Vec<&str> = defs.iter().map(|d| d.as_str()).collect();
        english.extend(main.iter().map(|s| s.en.as_str()));
        // Show a traditional form that differs, if there is one.
        let trad = e
            .trad
            .iter()
            .find(|t| **t != e.simp)
            .or(e.trad.first())
            .cloned()
            .unwrap_or_else(|| e.simp.clone());
        stmt.execute(params![
            id,
            e.simp,
            trad,
            e.pinyin,
            pinyin::display(&e.shown),
            pinyin::toneless(&e.pinyin),
            sort_key,
            kind,
            len as i64,
            e.hsk_char,
            e.hsk_word,
            (hsk != 99).then_some(hsk),
            (!e.word_types.is_empty()).then(|| e.word_types.join(", ")),
            gloss(e, &main),
            defs.iter().map(|d| d.as_str()).collect::<Vec<_>>().join("\n"),
            (!e.measure.is_empty()).then(|| e.measure.join("\n")),
            english.join("\n"),
        ])?;
        meta.execute(params![id, kind, e.hsk_char, e.hsk_word])?;
        let mut terms: Vec<String> = english.iter().flat_map(|text| meaning_terms(text)).collect();
        terms.sort();
        terms.dedup();
        for t in terms {
            meaning.execute(params![t, id])?;
        }
    }

    let mut stmt = tx.prepare("INSERT INTO chars (char, radical, strokes, hsk) VALUES (?1, ?2, ?3, ?4)")?;
    for (ch, info) in &data.chars {
        let radical = (!info.radical.is_empty()).then_some(info.radical.as_str());
        stmt.execute(params![ch, radical, info.strokes, data.hsk_chars.get(ch)])?;
    }
    let mut stmt = tx.prepare("INSERT INTO readings (char, pinyin) VALUES (?1, ?2)")?;
    for (ch, r) in &data.readings {
        stmt.execute(params![ch, r])?;
    }
    let mut stmt = tx.prepare("INSERT INTO senses (char, pinyin, pos, english, main) VALUES (?1, ?2, ?3, ?4, ?5)")?;
    for (ch, s) in &data.senses {
        stmt.execute(params![ch, s.pinyin, s.pos, s.en, s.main])?;
    }
    Ok(())
}

fn bz_lines(path: &Path) -> Result<impl Iterator<Item = std::io::Result<String>>> {
    Ok(BufReader::new(MultiBzDecoder::new(File::open(path)?).take(MAX_UNPACKED)).lines())
}

/// Tatoeba's `sentences_detailed`: id, lang, text, username, added, modified.
fn sentence_fields(line: &str) -> Option<(u64, &str, &str)> {
    let mut f = line.split('\t');
    let id = f.next()?.parse().ok()?;
    let _lang = f.next()?;
    let text = f.next()?;
    let user = f.next()?;
    Some((id, text, if user == "\\N" { "" } else { user }))
}

/// The same sentence written with other punctuation, spacing or letter case, or in traditional
/// characters, has the same key: `你好`, `你好！` and `你好。` are one sentence.
fn sentence_key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Tatoeba sentences, one row per distinct Chinese sentence. Variants that differ only in
/// punctuation or spacing are merged; their English translations are merged too (distinct ones,
/// oldest first, at most `MAX_TRANSLATIONS`), one per line. The pinyin is Tatoeba's own
/// transcription, which nearly every sentence has; for the rest it comes from the dictionary's
/// words (see `sentence_pinyin`).
/// Fewer sentences than this means Tatoeba's files were not read right.
const MIN_SENTENCES: usize = 10_000;

fn write_sentences(tx: &Connection, files: &[PathBuf; 4]) -> Result<usize> {
    let [cmn, links, eng, transcriptions] = files;
    let latin = read_transcriptions(transcriptions)?;
    let t2s = OpenCC::from_config(BuiltinConfig::T2s).map_err(|e| err(format!("OpenCC: {e}")))?;
    let mut zh: BTreeMap<u64, (String, String)> = BTreeMap::new();
    for line in bz_lines(cmn)? {
        let line = line?;
        if let Some((id, text, user)) = sentence_fields(&line) {
            zh.insert(id, (t2s.convert(trim_invisible(text)), user.to_string()));
        }
    }
    let mut linked: HashMap<u64, Vec<u64>> = HashMap::new();
    for line in bz_lines(links)? {
        let line = line?;
        let mut f = line.split('\t').map(|v| v.parse::<u64>());
        if let (Some(Ok(a)), Some(Ok(b))) = (f.next(), f.next())
            && zh.contains_key(&a)
        {
            linked.entry(a).or_default().push(b);
        }
    }
    let wanted: HashSet<u64> = linked.values().flatten().copied().collect();
    let mut en: HashMap<u64, (String, String)> = HashMap::new();
    for line in bz_lines(eng)? {
        let line = line?;
        if let Some((id, text, user)) = sentence_fields(&line)
            && wanted.contains(&id)
        {
            en.insert(id, (trim_invisible(text).to_string(), user.to_string()));
        }
    }

    // Group the translated sentences by key, in id order (oldest first).
    let mut groups: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for (id, (text, _)) in &zh {
        if linked.get(id).is_some_and(|l| l.iter().any(|e| en.contains_key(e))) {
            groups.entry(sentence_key(text)).or_default().push(*id);
        }
    }
    let words = dictionary_readings(tx)?;
    let mut stmt = tx.prepare("INSERT INTO sentences (id, zh, pinyin, en, author) VALUES (?1, ?2, ?3, ?4, ?5)")?;
    let mut count = 0;
    for (key, ids) in &groups {
        if key.is_empty() {
            continue;
        }
        // The oldest variant that ends like a sentence, else the oldest.
        let ends_well = |id: &u64| zh[id].0.ends_with(['。', '！', '？', '…', '.', '!', '?']);
        let first = ids.iter().copied().find(ends_well).unwrap_or(ids[0]);
        let mut translations: Vec<(u64, &str, &str)> = ids
            .iter()
            .flat_map(|id| linked[id].iter())
            .filter_map(|e| en.get(e).map(|(text, user)| (*e, text.as_str(), user.as_str())))
            .collect();
        translations.sort_by_key(|t| t.0);
        let mut seen = HashSet::new();
        translations.retain(|t| seen.insert(sentence_key(t.1)));
        translations.truncate(MAX_TRANSLATIONS);
        let text = &zh[&first].0;
        let english: Vec<&str> = translations.iter().map(|t| t.1).collect();
        // The chosen variant's transcription, else another variant's (only punctuation differs).
        let transcription = std::iter::once(&first).chain(ids).find_map(|id| latin.get(id));
        let pinyin = transcription.map_or_else(|| sentence_pinyin(text, &words), |(t, _)| tatoeba_pinyin(t));
        // Everyone whose text is shown: the sentence, its translations and its pinyin.
        let mut authors: Vec<&str> = Vec::new();
        for who in std::iter::once(zh[&first].1.as_str())
            .chain(translations.iter().map(|t| t.2))
            .chain(transcription.map(|(_, user)| user.as_str()))
        {
            if !who.is_empty() && !authors.contains(&who) {
                authors.push(who);
            }
        }
        stmt.execute(params![
            first as i64,
            text,
            pinyin,
            english.join("\n"),
            authors.join(", ")
        ])?;
        count += 1;
    }
    Ok(count)
}

const MAX_TRANSLATIONS: usize = 3;

/// Tatoeba's Mandarin transcriptions in Latin letters, by sentence id. The download is a tar
/// file holding one CSV (id, language, script, user, text); its 512-byte header gives the size.
fn read_transcriptions(path: &Path) -> Result<HashMap<u64, (String, String)>> {
    let mut reader = MultiBzDecoder::new(File::open(path)?).take(MAX_UNPACKED);
    let mut header = [0u8; 512];
    reader.read_exact(&mut header)?;
    let size = std::str::from_utf8(&header[124..136])
        .ok()
        .map(|s| s.trim_matches(|c: char| c == '\0' || c == ' '))
        .and_then(|s| u64::from_str_radix(s, 8).ok())
        .ok_or_else(|| err("the transcriptions file is not a tar file"))?;
    let mut out = HashMap::new();
    for line in BufReader::new(reader.take(size)).lines() {
        let line = line?;
        let mut f = line.splitn(5, '\t');
        if let (Some(id), Some("cmn"), Some("Latn"), Some(user), Some(text)) =
            (f.next(), f.next(), f.next(), f.next(), f.next())
            && let Ok(id) = id.parse()
        {
            let user = if user == "\\N" { "" } else { user };
            out.insert(id, (text.to_string(), user.to_string()));
        }
    }
    Ok(out)
}

/// A Tatoeba transcription (`Wo3 you3 san1 zhi1 gou3 , qi2zhong1 ...`) with tone marks
/// (`Wǒ yǒu sān zhī gǒu, qízhōng ...`). Syllables are letters followed by a tone digit; other
/// text, such as numbers or syllables already marked, is kept. Punctuation joins the word before.
/// Full-width letters, digits and signs become their ASCII forms first.
fn tatoeba_pinyin(text: &str) -> String {
    let text: String = text.chars().map(fold_width).collect();
    let mut words: Vec<String> = Vec::new();
    // An opening quote or bracket, waiting for the word it belongs to.
    let mut pending = String::new();
    let mut in_quote = false;
    for raw in text.split_whitespace() {
        let mut word = String::new();
        let mut syllables: Vec<String> = Vec::new();
        let mut letters = String::new();
        let flush = |word: &mut String, syllables: &mut Vec<String>| {
            if !syllables.is_empty() {
                word.push_str(&pinyin::display(&syllables.join(" ")));
                syllables.clear();
            }
        };
        for c in raw.chars().filter(|&c| !is_invisible(c)) {
            if c.is_ascii_alphabetic() || (c == ':' && !letters.is_empty()) {
                letters.push(c);
            } else if ('1'..='5').contains(&c) && is_syllable(&letters) {
                letters.push(c);
                syllables.push(std::mem::take(&mut letters));
            } else {
                flush(&mut word, &mut syllables);
                word.push_str(&std::mem::take(&mut letters));
                word.push(c);
            }
        }
        flush(&mut word, &mut syllables);
        word.push_str(&letters);
        // A word that is only punctuation joins the next word (an opening quote or bracket) or
        // the one before (anything else). A straight quote opens or closes by turns.
        let opening = !word.is_empty()
            && word
                .chars()
                .all(|c| matches!(c, '“' | '「' | '『' | '《' | '(') || (c == '"' && !in_quote));
        let closing = !word.is_empty()
            && word
                .chars()
                .all(|c| closing_punctuation(c).is_some() || ",.?!;:)%'".contains(c) || (c == '"' && in_quote));
        in_quote ^= word
            .chars()
            .filter(|c| matches!(c, '"' | '“' | '”' | '「' | '」' | '『' | '』'))
            .count()
            % 2
            == 1;
        let word: String = word
            .chars()
            .map(|c| match c {
                '“' | '「' | '『' | '《' => "\"".to_string(),
                c => closing_punctuation(c).map_or_else(|| c.to_string(), str::to_string),
            })
            .collect();
        if opening {
            pending.push_str(&word);
        } else if closing && !words.is_empty() {
            if let Some(prev) = words.last_mut() {
                prev.push_str(&word);
            }
        } else if !word.is_empty() {
            words.push(format!("{}{word}", std::mem::take(&mut pending)));
        }
    }
    // Tatoeba writes a capital only at the start; later sentences get one too (not after an
    // ellipsis, which in Chinese usually trails off mid-sentence).
    let mut out = String::new();
    for word in words {
        let before = out.trim_end();
        if before.ends_with(['.', '!', '?']) && !before.ends_with("...") {
            let mut chars = word.chars();
            out.extend(chars.next().map(char::to_uppercase).into_iter().flatten());
            out.push_str(chars.as_str());
        } else {
            out.push_str(&word);
        }
        out.push(' ');
    }
    out.pop();
    out
}

/// Text without spaces or invisible characters at either end.
fn trim_invisible(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || is_invisible(c))
}
/// A full-width ASCII character (`５`, `％`, `Ａ`) as its ASCII form; anything else as it is.
/// Chinese punctuation such as `，` and `：` is also in this block, so it becomes `,` and `:`.
fn fold_width(c: char) -> char {
    match c as u32 {
        0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        0x3000 => ' ',
        _ => c,
    }
}

/// Whether letters before a digit can be a pinyin syllable, so the digit is its tone: it needs a
/// vowel, or is one of the syllables without one (m, n, ng, hm, hng, r). `5x5` stays `5x5`.
fn is_syllable(letters: &str) -> bool {
    let lower = letters.to_ascii_lowercase();
    lower.contains(['a', 'e', 'i', 'o', 'u', 'v']) || matches!(lower.as_str(), "m" | "n" | "ng" | "hm" | "hng" | "r")
}

/// The longest word `sentence_pinyin` looks for.
const MAX_WORD: usize = 8;

/// A written form's best reading, as shown (the entry ranked first, lowest id), and whether
/// the HSK list has it as a word.
struct Word {
    reading: String,
    hsk: bool,
}

fn dictionary_readings(tx: &Connection) -> Result<HashMap<String, Word>> {
    let mut out = HashMap::new();
    let mut stmt = tx.prepare("SELECT simp, display, hsk_word IS NOT NULL FROM entries ORDER BY id")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        out.entry(r.get(0)?).or_insert(Word {
            reading: r.get(1)?,
            hsk: r.get(2)?,
        });
    }
    Ok(out)
}

/// Pinyin for a sentence, words separated by spaces. Chinese punctuation becomes its ASCII form;
/// Latin words and numbers are kept; each run of Chinese is split into dictionary words by
/// `segment` and each word read as its first-ranked entry. Tones are the dictionary's, without
/// spoken tone changes (一 is yī, 不 is bù).
fn sentence_pinyin(text: &str, words: &HashMap<String, Word>) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    // After an opening bracket or quote the next word follows without a space.
    let mut glue = true;
    let push_word = |out: &mut String, glue: &mut bool, word: &str| {
        if !*glue {
            out.push(' ');
        }
        out.push_str(word);
        *glue = false;
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '“' | '「' | '『' | '（') {
            if !glue {
                out.push(' ');
            }
            out.push(if c == '（' { '(' } else { '"' });
            glue = true;
            i += 1;
        } else if let Some(p) = closing_punctuation(c) {
            out.push_str(p);
            glue = false;
            i += 1;
        } else if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii() {
            let n = chars[i..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric())
                .count()
                .max(1);
            let word: String = chars[i..i + n].iter().collect();
            if n == 1 && !c.is_ascii_alphanumeric() {
                out.push(c);
            } else {
                push_word(&mut out, &mut glue, &word);
            }
            i += n;
        } else {
            let n = chars[i..]
                .iter()
                .take_while(|c| !c.is_whitespace() && !c.is_ascii() && closing_punctuation(**c).is_none())
                .take_while(|c| !matches!(c, '“' | '「' | '『' | '（'))
                .count();
            for word in segment(&chars[i..i + n], words) {
                push_word(&mut out, &mut glue, &word);
            }
            i += n;
        }
    }
    out.trim().to_string()
}

fn closing_punctuation(c: char) -> Option<&'static str> {
    Some(match c {
        '，' | '、' => ",",
        '。' => ".",
        '！' => "!",
        '？' => "?",
        '：' => ":",
        '；' => ";",
        '”' | '」' | '』' | '》' => "\"",
        '）' => ")",
        '…' | '⋯' => "...",
        '﹐' => ",",
        _ => return None,
    })
}

/// A run of Chinese as the readings of its words, by bidirectional maximum matching: the longest
/// dictionary word (up to `MAX_WORD` characters) is taken from the front and, separately, from
/// the back. The split with fewer words wins, then the one with fewer single characters, then the
/// one with fewer longer words outside the HSK list (迟到了 is 迟到 了, not 迟 到了), then the
/// backward one, which is right more often (祝你好运 is 祝 你 好运, not 祝 你好 运). A character
/// the dictionary does not know stays as it is.
fn segment(run: &[char], words: &HashMap<String, Word>) -> Vec<String> {
    let lookup = |piece: &[char]| words.get(&piece.iter().collect::<String>());
    // The length of the longest word in `run[from..to]` that starts at `from` (or ends at `to`).
    let longest = |from: usize, to: usize, at_start: bool| -> usize {
        (2..=(to - from).min(MAX_WORD))
            .rev()
            .find(|&n| {
                lookup(if at_start {
                    &run[from..from + n]
                } else {
                    &run[to - n..to]
                })
                .is_some()
            })
            .unwrap_or(1)
    };
    let mut forward: Vec<&[char]> = Vec::new();
    let mut i = 0;
    while i < run.len() {
        let n = longest(i, run.len(), true);
        forward.push(&run[i..i + n]);
        i += n;
    }
    let mut backward: Vec<&[char]> = Vec::new();
    let mut end = run.len();
    while end > 0 {
        let n = longest(0, end, false);
        backward.push(&run[end - n..end]);
        end -= n;
    }
    backward.reverse();
    let score = |split: &[&[char]]| {
        let singles = split.iter().filter(|w| w.len() == 1).count();
        let rare = split
            .iter()
            .filter(|w| w.len() > 1 && lookup(w).is_some_and(|x| !x.hsk))
            .count();
        (split.len(), singles, rare)
    };
    let best = if score(&forward) < score(&backward) {
        forward
    } else {
        backward
    };
    best.into_iter()
        .map(|w| lookup(w).map_or_else(|| w.iter().collect(), |x| x.reading.clone()))
        .collect()
}

fn write_strokes(tx: &rusqlite::Transaction, path: &Path) -> Result<usize> {
    #[derive(serde::Deserialize, serde::Serialize)]
    struct Graphic {
        #[serde(skip_serializing)]
        character: String,
        strokes: Vec<String>,
        medians: Vec<Vec<[f32; 2]>>,
    }
    let mut stmt = tx.prepare("INSERT OR REPLACE INTO strokes (char, data) VALUES (?1, ?2)")?;
    let mut count = 0;
    for line in BufReader::new(File::open(path)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let g: Graphic = serde_json::from_str(&line)?;
        if g.strokes.len() != g.medians.len() {
            return Err(err(format!("{}: strokes and medians differ in number", g.character)));
        }
        stmt.execute(params![g.character, serde_json::to_string(&g)?])?;
        count += 1;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tatoeba_transcriptions_get_tone_marks() {
        assert_eq!(
            tatoeba_pinyin("Wo3 you3 san1 zhi1 gou3 , qi2zhong1 yi1 zhi1 shi4 gong1 de5 ."),
            "Wǒ yǒu sān zhī gǒu, qízhōng yī zhī shì gōng de."
        );
        assert_eq!(tatoeba_pinyin("Bu4 . ying1gai1 ."), "Bù. Yīnggāi.");
        assert_eq!(tatoeba_pinyin("\u{AD}hao3 ... a1"), "hǎo... ā");
        assert_eq!(
            tatoeba_pinyin("dao4 Hua4 Shan1 lu4 200 nong4 40hao4 men2kou3 ."),
            "dào Huà Shān lù 200 nòng 40hào ménkǒu."
        );
        assert_eq!(
            tatoeba_pinyin("Ta1 shi4 nv3ren2 「 hao3 」 ！"),
            "Tā shì nǚrén \"hǎo\"!"
        );
        assert_eq!(tatoeba_pinyin("Ta1 shuo1 \" hao3 \" ."), "Tā shuō \"hǎo\".");
        assert_eq!(tatoeba_pinyin("wǒ ai4 ni3\u{200B}"), "wǒ ài nǐ");
        assert_eq!(
            tatoeba_pinyin("kan4 《 Hong2lou2meng4 》 ⋯⋯"),
            "kàn \"Hónglóumèng\"......"
        );
        assert_eq!(tatoeba_pinyin("５x５ deng3yu2 ２５ ％ ﹐ hao3"), "5x5 děngyú 25%, hǎo");
    }

    #[test]
    fn sentence_variants_share_a_key() {
        assert_eq!(sentence_key("你好！"), sentence_key("你好。"));
        assert_eq!(sentence_key("你好"), sentence_key(" 你 好 "));
        assert_eq!(sentence_key("你好吗？"), "你好吗");
        assert_eq!(sentence_key("I'm Tom."), sentence_key("im tom"));
        assert_ne!(sentence_key("你好"), sentence_key("你好吗"));
    }

    #[test]
    fn pinyin_of_a_sentence() {
        let words = test_words(&[
            ("你", "nǐ"),
            ("你好", "nǐhǎo"),
            ("吗", "ma"),
            ("好", "hǎo"),
            ("我", "wǒ"),
        ]);
        assert_eq!(sentence_pinyin("你好吗？", &words), "nǐhǎo ma?");
        assert_eq!(sentence_pinyin("我好，你好！", &words), "wǒ hǎo, nǐhǎo!");
        assert_eq!(sentence_pinyin("我有3个iPhone。", &words), "wǒ 有 3 个 iPhone.");
        let more = test_words(&[
            ("祝", "zhù"),
            ("你", "nǐ"),
            ("你好", "nǐhǎo"),
            ("好运", "hǎoyùn"),
            ("运", "yùn"),
        ]);
        assert_eq!(sentence_pinyin("祝你好运！", &more), "zhù nǐ hǎoyùn!");
        let mut late = test_words(&[("迟", "chí"), ("到", "dào"), ("了", "le"), ("迟到", "chídào")]);
        late.insert(
            "到了".into(),
            Word {
                reading: "dàoliǎo".into(),
                hsk: false,
            },
        );
        assert_eq!(sentence_pinyin("迟到了。", &late), "chídào le.");
        assert_eq!(sentence_pinyin("我：“你好”我（好）", &words), "wǒ: \"nǐhǎo\" wǒ (hǎo)");
    }

    /// HSK words, for the pinyin tests.
    fn test_words(list: &[(&str, &str)]) -> HashMap<String, Word> {
        list.iter()
            .map(|(a, b)| {
                (
                    a.to_string(),
                    Word {
                        reading: b.to_string(),
                        hsk: true,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn control_characters_never_reach_the_database() {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(crate::dict::SCHEMA).unwrap();
        let tx = db.transaction().unwrap();
        tx.execute(
            "INSERT INTO sentences (id, zh, pinyin, en, author) VALUES (1, ?1, '', ?2, 'x')",
            ["你好\u{1b}[2J", "a\u{202E}b\nc\u{7}"],
        )
        .unwrap();
        strip_unsafe_text(&tx).unwrap();
        let (zh, en): (String, String) = tx
            .query_row("SELECT zh, en FROM sentences", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((zh.as_str(), en.as_str()), ("你好[2J", "ab\nc"));
    }

    #[test]
    fn cedict_line() {
        let (t, s, r, d) =
            parse_cedict_line("愛人 爱人 [ai4 ren5] /spouse (PRC)/lover (non-PRC)/CL:個|个[ge4]/").unwrap();
        assert_eq!((t, s, r), ("愛人", "爱人", "ai4 ren5"));
        assert!(d.starts_with("/spouse"));
        assert_eq!(measure_word("個|个[ge4]").unwrap(), "个 gè");
        assert_eq!(measure_word("本[ben3]").unwrap(), "本 běn");
    }

    #[test]
    fn levels_and_letters() {
        assert_eq!(hsk_level("四级（五级）"), Some(4));
        assert_eq!(hsk_level("七-九级"), Some(7));
        assert_eq!(plain_letters("yìqǐ"), "yiqi");
        assert_eq!(plain_letters("nǚ’ér"), "nver");
        assert_eq!(plain_letters("Zhōngwén"), "zhongwen");
        assert_eq!(strip_leading_notes("(bound form) row; line"), "row; line");
        assert_eq!(
            strip_leading_notes("(third-person singular) (since x) he; him"),
            "he; him"
        );
        assert_eq!(strip_leading_notes("(in) the same place"), "(in) the same place");
        assert_eq!(
            tidy_def("erhua variant of 一點|一点[yi1 dian3]"),
            "erhua variant of 一点"
        );
        assert_eq!(tidy_def("school (CL:所[suo3])"), "school");
        assert_eq!(tidy_def("see 道行[dao4 heng2]"), "see 道行");
        assert_eq!(tidy_def("to love"), "to love");
        assert_eq!(strip_leading_notes("(literary) to sigh"), "to sigh");
    }

    #[test]
    fn unreadable_sentences_leave_them_out() {
        let dir = crate::testutil::temp_dir();
        let mut inputs = crate::testutil::fixture_inputs(&dir);
        // Not bzip2: as if Tatoeba had changed its export.
        let junk: [PathBuf; 4] = ["a", "b", "c", "d"].map(|n| {
            let p = dir.join(n);
            std::fs::write(&p, "not a tatoeba file").unwrap();
            p
        });
        inputs.sentences = Some(junk);
        let out = dir.join("dictionary.db");
        let report = build(&inputs, &out).unwrap();
        assert!(report.sentences_error.is_some());
        let crate::dict::Health::Ready(info) = crate::dict::check(&out) else {
            panic!("the dictionary should be ready")
        };
        assert!(info.missing.contains(&"sentences"));
    }

    #[test]
    fn fixture_dictionary() {
        let d = crate::testutil::dict();
        let row = |simp: &str, py: &str| -> (String, String, Option<u8>, Option<u8>, Option<String>, String) {
            d.db.query_row(
                "SELECT display, trad, hsk_char, hsk_word, measure, gloss FROM entries WHERE simp = ?1 AND pinyin = ?2",
                [simp, py],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .unwrap()
        };
        // 爱 appears twice in the source with the same reading: one entry.
        let n: i64 =
            d.db.query_row("SELECT count(*) FROM entries WHERE simp = '爱'", [], |r| r.get(0))
                .unwrap();
        assert_eq!(n, 1);
        let ai = row("爱", "ai4");
        assert_eq!((ai.2, ai.3), (Some(1), Some(1)));
        assert_eq!(ai.5, "to love; to be fond of");
        // The common reading is shown, not the proper noun one.
        let shu = row("书", "shu1");
        assert_eq!((shu.0.as_str(), shu.1.as_str()), ("shū", "書"));
        assert_eq!(shu.4.as_deref(), Some("本 běn\n册 cè"));
        // HSK spoken tones (yìqǐ) still find the dictionary reading.
        assert_eq!(row("一起", "yi1 qi3").3, Some(2));
        assert_eq!(row("一起", "yi1 qi3").5, "(in) the same place");
        assert_eq!(row("行", "hang2").3, Some(7));
        assert_eq!(row("行", "xing2").2, Some(3));
        assert_eq!(row("女儿", "nv3 er2").0, "nǚ’ér");
        // A character CC-CEDICT lacks comes from hanzidict.
        assert_eq!(row("朳", "ba1").5, "a rake without teeth");
        assert_eq!(row("伊", "yi1").0, "Yī");
    }
}
