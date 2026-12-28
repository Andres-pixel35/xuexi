//! Export and import of progress: CSV (two files) or JSON (one file), both
//! with the review history. Import merges, previews first, and applies the
//! good rows in one transaction.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::dict::Dict;
use crate::error::{Context, Result, err};
use crate::pinyin;
use crate::progress::{self, Key, Status};
use crate::text;
use crate::time;

pub const FORMAT_VERSION: u32 = 1;
pub const PROGRESS_CSV: &str = "progress.csv";
pub const REVIEWS_CSV: &str = "reviews.csv";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Csv,
    Json,
}

/// A row of `progress.csv`, or an item in JSON. Times are ISO 8601 UTC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemRow {
    pub kind: String,
    pub hanzi: String,
    pub pinyin: String,
    pub status: String,
    pub status_changed_at: String,
    #[serde(default)]
    pub due_at: Option<String>,
    #[serde(default)]
    pub stability: Option<f32>,
    #[serde(default)]
    pub difficulty: Option<f32>,
}

/// A row of `reviews.csv`, or a review in JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewRow {
    pub kind: String,
    pub hanzi: String,
    pub pinyin: String,
    pub reviewed_at: String,
    pub typed: String,
    pub correct: bool,
    pub rating: u8,
}

#[derive(Serialize, Deserialize)]
struct JsonFile {
    format_version: u32,
    items: Vec<ItemRow>,
    reviews: Vec<ReviewRow>,
}

fn item_rows(dict: &Dict) -> Result<Vec<ItemRow>> {
    let mut stmt = dict.db.prepare(
        "SELECT kind, hanzi, pinyin, status, status_changed_at, due_at, stability, difficulty
         FROM items ORDER BY kind, hanzi, pinyin",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(ItemRow {
                kind: r.get(0)?,
                hanzi: r.get(1)?,
                pinyin: r.get(2)?,
                status: r.get(3)?,
                status_changed_at: time::format(r.get(4)?),
                due_at: r.get::<_, Option<i64>>(5)?.map(time::format),
                // Stored from f32, so this is exact.
                stability: r.get::<_, Option<f64>>(6)?.map(|v| v as f32),
                difficulty: r.get::<_, Option<f64>>(7)?.map(|v| v as f32),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn review_rows(dict: &Dict) -> Result<Vec<ReviewRow>> {
    let mut stmt = dict.db.prepare(
        "SELECT kind, hanzi, pinyin, reviewed_at, typed, correct, rating FROM reviews
         ORDER BY reviewed_at, kind, hanzi, pinyin",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(ReviewRow {
                kind: r.get(0)?,
                hanzi: r.get(1)?,
                pinyin: r.get(2)?,
                reviewed_at: time::format(r.get(3)?),
                typed: r.get(4)?,
                correct: r.get(5)?,
                rating: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

#[derive(Debug)]
pub struct Exported {
    pub items: usize,
    pub reviews: usize,
    pub files: Vec<PathBuf>,
}

/// CSV writes `progress.csv` and `reviews.csv` into the folder `path`;
/// JSON writes the file `path`.
pub fn export(dict: &Dict, format: Format, path: &Path) -> Result<Exported> {
    let items = item_rows(dict)?;
    let reviews = review_rows(dict)?;
    let files = match format {
        Format::Json => {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent)?;
            }
            let doc = JsonFile {
                format_version: FORMAT_VERSION,
                items: items.clone(),
                reviews: reviews.clone(),
            };
            write_atomic(path, (serde_json::to_string_pretty(&doc)? + "\n").as_bytes())?;
            vec![path.to_path_buf()]
        }
        Format::Csv => {
            if path.is_file() {
                return Err(err(format!(
                    "{} is a file. CSV export writes two files, so give a folder.",
                    path.display()
                )));
            }
            fs::create_dir_all(path)?;
            let p = path.join(PROGRESS_CSV);
            let r = path.join(REVIEWS_CSV);
            write_atomic(&p, &csv_bytes(&PROGRESS_HEADER, &items)?)?;
            write_atomic(&r, &csv_bytes(&REVIEWS_HEADER, &reviews)?)?;
            vec![p, r]
        }
    };
    Ok(Exported {
        items: items.len(),
        reviews: reviews.len(),
        files,
    })
}

const PROGRESS_HEADER: [&str; 8] = [
    "kind",
    "hanzi",
    "pinyin",
    "status",
    "status_changed_at",
    "due_at",
    "stability",
    "difficulty",
];
const REVIEWS_HEADER: [&str; 7] = ["kind", "hanzi", "pinyin", "reviewed_at", "typed", "correct", "rating"];

fn csv_bytes<T: Serialize>(header: &[&str], rows: &[T]) -> Result<Vec<u8>> {
    let mut w = csv::WriterBuilder::new().has_headers(false).from_writer(Vec::new());
    // Written by hand so that an empty file still has its header line.
    w.write_record(header)?;
    for row in rows {
        w.serialize(row)?;
    }
    w.into_inner().map_err(|e| err(e.to_string()))
}

/// Writes next to the target, then renames: a crash never leaves half a file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = PathBuf::from(tmp);
    let fail = |e: std::io::Error| {
        let _ = fs::remove_file(&tmp);
        err(format!(
            "Could not write {}: {}.",
            path.display(),
            crate::error::without_os_code(&e.to_string())
        ))
    };
    fs::write(&tmp, bytes).map_err(fail)?;
    fs::rename(&tmp, path).map_err(fail)?;
    Ok(())
}

/// Larger imports get a warning: an export with a million reviews is about 100 MB, and reading a
/// file this size can take a while and a lot of memory (JSON is read whole).
const LARGE_IMPORT_BYTES: u64 = 100 * 1024 * 1024;

/// A warning for an import of more than `LARGE_IMPORT_BYTES` (both CSV files of a folder count).
/// Nothing is refused: the warning only says why it may be slow.
pub fn size_warning(path: &Path) -> Option<String> {
    let size = |p: &Path| fs::metadata(p).map_or(0, |m| if m.is_file() { m.len() } else { 0 });
    let bytes = if path.is_dir() {
        size(&path.join(PROGRESS_CSV)) + size(&path.join(REVIEWS_CSV))
    } else {
        size(path)
    };
    (bytes > LARGE_IMPORT_BYTES).then(|| {
        format!(
            "Large file ({} MB): importing it may be slow and use a lot of memory.",
            bytes / (1024 * 1024)
        )
    })
}

/// A row that cannot be imported, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Rejected {
    pub file: String,
    /// The line in a CSV file, or the position in a JSON list.
    pub line: usize,
    pub reason: String,
}

/// Where a row came from: the file and the line (or the position in a JSON list).
type At = (String, usize);

struct Item {
    at: At,
    key: Key,
    status: Status,
    changed_at: i64,
}

struct Rev {
    at: At,
    key: Key,
    review: progress::Review,
}

/// What an import would do. Nothing has changed yet.
pub struct Preview {
    pub reviews_to_add: usize,
    pub reviews_present: usize,
    /// Items whose status record the file replaces (newer change wins).
    pub statuses_to_update: usize,
    pub items_matching: usize,
    pub rejected: Vec<Rejected>,
    items: Vec<Item>,
    reviews: Vec<Rev>,
}

/// A time more than a day ahead of this computer's clock (a day allows for clocks that are a
/// little off). A status or review dated in the future would freeze the card until that date.
fn in_future(t: i64) -> bool {
    t > time::now() + progress::DAY
}

fn check_item(row: &ItemRow, at: At) -> std::result::Result<Item, String> {
    let kind = Key::kind_from(&row.kind).ok_or_else(|| format!("kind “{}” is not char or word", row.kind))?;
    let status =
        Status::parse(&row.status).ok_or_else(|| format!("status “{}” is not new, learning or known", row.status))?;
    let changed_at = time::parse(&row.status_changed_at).ok_or_else(|| {
        format!(
            "status_changed_at “{}” is not a time like 2026-12-13T18:58:07Z",
            row.status_changed_at
        )
    })?;
    if in_future(changed_at) {
        return Err(format!(
            "status_changed_at {} is in the future",
            row.status_changed_at.trim()
        ));
    }
    Ok(Item {
        at,
        key: key(kind, &row.hanzi, &row.pinyin)?,
        status,
        changed_at,
    })
}

fn check_review(row: &ReviewRow, at: At) -> std::result::Result<Rev, String> {
    let kind = Key::kind_from(&row.kind).ok_or_else(|| format!("kind “{}” is not char or word", row.kind))?;
    if !(1..=4).contains(&row.rating) {
        return Err(format!("rating {} is not 1 to 4", row.rating));
    }
    let reviewed_at = time::parse(&row.reviewed_at).ok_or_else(|| {
        format!(
            "reviewed_at “{}” is not a time like 2026-12-13T18:58:07Z",
            row.reviewed_at
        )
    })?;
    if in_future(reviewed_at) {
        return Err(format!("reviewed_at {} is in the future", row.reviewed_at.trim()));
    }
    Ok(Rev {
        at,
        key: key(kind, &row.hanzi, &row.pinyin)?,
        review: progress::Review {
            reviewed_at,
            typed: text::printable(&row.typed),
            correct: row.correct,
            rating: row.rating,
        },
    })
}

fn key(kind: &'static str, hanzi: &str, reading: &str) -> std::result::Result<Key, String> {
    let hanzi = text::printable(hanzi.trim());
    let reading = pinyin::normalize(&text::printable(reading));
    if hanzi.is_empty() {
        return Err("hanzi is empty".into());
    }
    if reading.is_empty() {
        return Err("pinyin is empty".into());
    }
    Ok(Key {
        kind,
        hanzi,
        pinyin: reading,
    })
}

/// Reads one CSV file, rows with their line numbers. The header tells
/// progress from reviews.
fn read_csv(path: &Path, items: &mut Vec<Item>, reviews: &mut Vec<Rev>, rejected: &mut Vec<Rejected>) -> Result<()> {
    let name = path
        .file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let mut rdr = csv::ReaderBuilder::new()
        .from_path(path)
        .context(format!("cannot read {}", path.display()))?;
    let headers = rdr.headers()?.clone();
    let has = |c: &str| headers.iter().any(|h| h.trim_start_matches('\u{FEFF}') == c);
    let is_reviews = has("reviewed_at");
    if !is_reviews && !has("status") {
        return Err(err(format!(
            "{name} is not a progress.csv or reviews.csv file from xuexi"
        )));
    }
    let mut record = csv::StringRecord::new();
    loop {
        let line = rdr.position().line() as usize;
        match rdr.read_record(&mut record) {
            Ok(false) => break,
            Ok(true) => {
                let line = record.position().map_or(line, |p| p.line() as usize);
                let outcome = if is_reviews {
                    record
                        .deserialize::<ReviewRow>(Some(&headers))
                        .map_err(|e| field_error(&e))
                        .and_then(|row| check_review(&row, (name.clone(), line)))
                        .map(|r| reviews.push(r))
                } else {
                    record
                        .deserialize::<ItemRow>(Some(&headers))
                        .map_err(|e| field_error(&e))
                        .and_then(|row| check_item(&row, (name.clone(), line)))
                        .map(|i| items.push(i))
                };
                if let Err(reason) = outcome {
                    rejected.push(Rejected {
                        file: name.clone(),
                        line,
                        reason: text::printable(&reason),
                    });
                }
            }
            Err(e) => rejected.push(Rejected {
                file: name.clone(),
                line,
                reason: text::printable(&e.to_string()),
            }),
        }
    }
    Ok(())
}

/// A readable message from a CSV field error.
fn field_error(e: &csv::Error) -> String {
    match e.kind() {
        csv::ErrorKind::Deserialize { err, .. } => {
            let field = err.field().map(|f| format!("column {}: ", f + 1)).unwrap_or_default();
            format!("{field}{}", err.kind())
        }
        _ => e.to_string(),
    }
}

fn read_json(path: &Path, items: &mut Vec<Item>, reviews: &mut Vec<Rev>, rejected: &mut Vec<Rejected>) -> Result<()> {
    let text = fs::read_to_string(path).context(format!("cannot read {}", path.display()))?;
    let doc: serde_json::Value =
        serde_json::from_str(&text).context(format!("{} is not valid JSON", path.display()))?;
    let version = doc.get("format_version").and_then(serde_json::Value::as_u64);
    if version != Some(u64::from(FORMAT_VERSION)) {
        return Err(err(format!(
            "{} is not a xuexi export (format_version {FORMAT_VERSION} expected)",
            path.display()
        )));
    }
    let list = |field: &str| doc.get(field).and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for (i, v) in list("items").into_iter().enumerate() {
        match serde_json::from_value::<ItemRow>(v)
            .map_err(|e| e.to_string())
            .and_then(|r| check_item(&r, ("items".into(), i + 1)))
        {
            Ok(item) => items.push(item),
            Err(reason) => rejected.push(Rejected {
                file: "items".into(),
                line: i + 1,
                reason: text::printable(&reason),
            }),
        }
    }
    for (i, v) in list("reviews").into_iter().enumerate() {
        match serde_json::from_value::<ReviewRow>(v)
            .map_err(|e| e.to_string())
            .and_then(|r| check_review(&r, ("reviews".into(), i + 1)))
        {
            Ok(review) => reviews.push(review),
            Err(reason) => rejected.push(Rejected {
                file: "reviews".into(),
                line: i + 1,
                reason: text::printable(&reason),
            }),
        }
    }
    Ok(())
}

/// Whether the file opens with `{`, which no CSV header here does: an export written to a name
/// without `.json` is still read back.
fn starts_like_json(path: &Path) -> bool {
    let mut head = [0u8; 64];
    fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .is_ok_and(|n| head[..n].trim_ascii_start().starts_with(b"{"))
}

/// Reads an export (a JSON file, one CSV file, or a folder with both CSV
/// files) and works out what importing it would change.
pub fn preview(dict: &Dict, path: &Path) -> Result<Preview> {
    let (mut items, mut reviews, mut rejected) = (Vec::new(), Vec::new(), Vec::new());
    if path.is_dir() {
        let mut found = false;
        for name in [PROGRESS_CSV, REVIEWS_CSV] {
            let p = path.join(name);
            if p.is_file() {
                found = true;
                read_csv(&p, &mut items, &mut reviews, &mut rejected)?;
            }
        }
        if !found {
            return Err(err(format!(
                "{} has no {PROGRESS_CSV} or {REVIEWS_CSV}",
                path.display()
            )));
        }
    } else if path.is_file() {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) || starts_like_json(path) {
            read_json(path, &mut items, &mut reviews, &mut rejected)?;
        } else {
            read_csv(path, &mut items, &mut reviews, &mut rejected)?;
        }
    } else {
        return Err(err(format!("{} does not exist", path.display())));
    }

    // Rows for an entry this dictionary does not have would never show in any list: skipped.
    // The kind is the dictionary's: a row is identified by hanzi and reading, so a file that says
    // `word` for 爱 must not make it count as a word, or hold a second copy of a review.
    let mut in_dict = dict
        .db
        .prepare("SELECT kind FROM entries WHERE simp = ?1 AND pinyin = ?2")?;
    let mut spelled = dict.db.prepare("SELECT 1 FROM entries WHERE simp = ?1")?;
    let mut known = |key: &mut Key, at: &At| -> Result<bool> {
        let kind: Option<i64> = in_dict
            .query_row(rusqlite::params![key.hanzi, key.pinyin], |r| r.get(0))
            .optional()?;
        if let Some(kind) = kind {
            key.kind = if kind == 1 { "char" } else { "word" };
        }
        let found = kind.is_some();
        if !found {
            // Progress is kept per reading: say whether the word or only this reading is missing.
            let reason = if spelled.exists([&key.hanzi])? {
                format!("{} has no reading {} in the dictionary", key.hanzi, key.pinyin)
            } else {
                format!("{} is not in the dictionary", key.hanzi)
            };
            rejected.push(Rejected {
                file: at.0.clone(),
                line: at.1,
                reason,
            });
        }
        Ok(found)
    };
    let mut kept_items = Vec::new();
    for mut item in items {
        if known(&mut item.key, &item.at)? {
            kept_items.push(item);
        }
    }
    let mut kept_reviews = Vec::new();
    for mut r in reviews {
        if known(&mut r.key, &r.at)? {
            kept_reviews.push(r);
        }
    }
    let (items, reviews) = (kept_items, kept_reviews);
    drop((in_dict, spelled));
    rejected.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));

    // Reviews: a duplicate has the same kind, hanzi, pinyin and time.
    let mut seen: BTreeSet<(Key, i64)> = BTreeSet::new();
    let mut new_reviews = Vec::new();
    let mut present = 0;
    let mut exists = dict
        .db
        .prepare("SELECT 1 FROM reviews WHERE kind = ?1 AND hanzi = ?2 AND pinyin = ?3 AND reviewed_at = ?4")?;
    for r in reviews {
        let id = (r.key.clone(), r.review.reviewed_at);
        let in_db = exists.exists(rusqlite::params![
            r.key.kind,
            r.key.hanzi,
            r.key.pinyin,
            r.review.reviewed_at
        ])?;
        if in_db || !seen.insert(id) {
            present += 1;
        } else {
            new_reviews.push(r);
        }
    }
    drop(exists);

    // Statuses: per item, the newer change wins.
    let mut newest: BTreeMap<Key, Item> = BTreeMap::new();
    for item in items {
        match newest.get(&item.key) {
            Some(old) if old.changed_at >= item.changed_at => {}
            _ => {
                newest.insert(item.key.clone(), item);
            }
        }
    }
    let mut updates = Vec::new();
    let mut matching = 0;
    for (_, item) in newest {
        match progress::record(&dict.db, &item.key)? {
            Some((s, t)) if t > item.changed_at || (t == item.changed_at && s == item.status) => matching += 1,
            _ => updates.push(item),
        }
    }
    Ok(Preview {
        reviews_to_add: new_reviews.len(),
        reviews_present: present,
        statuses_to_update: updates.len(),
        items_matching: matching,
        rejected,
        items: updates,
        reviews: new_reviews,
    })
}

/// Applies a preview's good rows in one transaction and recalculates every
/// card they touch from its merged history.
pub fn apply(dict: &Dict, preview: &Preview) -> Result<()> {
    let tx = dict.db.unchecked_transaction()?;
    let mut touched: BTreeMap<Key, Option<(Status, i64)>> = BTreeMap::new();
    for r in &preview.reviews {
        tx.execute(
            "INSERT OR IGNORE INTO reviews (kind, hanzi, pinyin, reviewed_at, typed, correct, rating)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                r.key.kind,
                r.key.hanzi,
                r.key.pinyin,
                r.review.reviewed_at,
                r.review.typed,
                r.review.correct,
                r.review.rating
            ],
        )?;
        touched.entry(r.key.clone()).or_insert(None);
    }
    for item in &preview.items {
        // A change made after the preview (in the app, or by another xuexi) is newer: it stays.
        let newer = progress::record(&tx, &item.key)?.is_some_and(|(_, t)| t > item.changed_at);
        touched.insert(item.key.clone(), (!newer).then_some((item.status, item.changed_at)));
    }
    for (key, imported) in touched {
        let record = match imported {
            Some(rec) => rec,
            None => match progress::record(&tx, &key)? {
                Some(rec) => rec,
                // Reviews of an item the file gives no status for: it was being learned.
                None => {
                    let first: i64 = tx.query_row(
                        "SELECT min(reviewed_at) FROM reviews WHERE hanzi = ?1 AND pinyin = ?2",
                        rusqlite::params![key.hanzi, key.pinyin],
                        |r| r.get(0),
                    )?;
                    (Status::Learning, first)
                }
            },
        };
        progress::recompute(&tx, &key, record)?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::by_hanzi;
    use crate::progress::{Review, review, set_status};

    fn sample(dict: &Dict) {
        // In the past: an import refuses times in the future.
        let t0 = 1_700_000_000;
        let ai = &by_hanzi(dict, "爱").unwrap()[0];
        let shu = &by_hanzi(dict, "书").unwrap()[0];
        let yh = &by_hanzi(dict, "银行").unwrap()[0];
        set_status(dict, ai, Status::Learning, t0).unwrap();
        set_status(dict, shu, Status::Learning, t0).unwrap();
        set_status(dict, yh, Status::Known, t0 + 1).unwrap();
        let mut t = t0 + 60;
        for rating in [3, 1, 3, 4] {
            let c = review(
                dict,
                ai,
                &Review {
                    reviewed_at: t,
                    typed: "ai4".into(),
                    correct: rating > 1,
                    rating,
                },
            )
            .unwrap();
            t = c.due_at.unwrap();
        }
        review(
            dict,
            shu,
            &Review {
                reviewed_at: t0 + 70,
                typed: "shu4".into(),
                correct: false,
                rating: 1,
            },
        )
        .unwrap();
    }

    fn read_all(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .map(|p| {
                (
                    p.file_name().unwrap().to_string_lossy().into_owned(),
                    fs::read(&p).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    }

    #[test]
    fn export_delete_import_export_is_identical() {
        for format in [Format::Csv, Format::Json] {
            let a = crate::testutil::dict();
            sample(&a);
            let dir1 = crate::testutil::temp_dir();
            let dir2 = crate::testutil::temp_dir();
            let (p1, p2) = match format {
                Format::Csv => (dir1.clone(), dir2.clone()),
                Format::Json => (dir1.join("progress.json"), dir2.join("progress.json")),
            };
            let out = export(&a, format, &p1).unwrap();
            assert_eq!((out.items, out.reviews), (3, 5));
            // A fresh, empty progress database.
            let b = crate::testutil::dict();
            let pre = preview(&b, &p1).unwrap();
            assert!(pre.rejected.is_empty(), "{:?}", pre.rejected);
            assert_eq!((pre.reviews_to_add, pre.statuses_to_update), (5, 3));
            apply(&b, &pre).unwrap();
            export(&b, format, &p2).unwrap();
            assert_eq!(read_all(&dir1), read_all(&dir2), "{format:?}");
            // Importing again adds nothing.
            let again = preview(&b, &p1).unwrap();
            assert_eq!(
                (again.reviews_to_add, again.reviews_present, again.statuses_to_update),
                (0, 5, 0)
            );
            assert_eq!(again.items_matching, 3);
        }
    }

    #[test]
    fn json_is_read_back_from_any_file_name() {
        let a = crate::testutil::dict();
        sample(&a);
        let path = crate::testutil::temp_dir().join("backup");
        export(&a, Format::Json, &path).unwrap();
        let pre = preview(&crate::testutil::dict(), &path).unwrap();
        assert_eq!((pre.reviews_to_add, pre.statuses_to_update), (5, 3));
    }

    #[test]
    fn bad_rows_are_listed_by_line() {
        let d = crate::testutil::dict();
        let dir = crate::testutil::temp_dir();
        let p = dir.join("reviews.csv");
        fs::write(
            &p,
            "kind,hanzi,pinyin,reviewed_at,typed,correct,rating\n\
             char,爱,ai4,2026-12-13T18:00:00Z,ai4,true,3\n\
             char,爱,ai4,2026-12-13T19:00:00Z,ai4,true,7\n\
             word,银行,yin2 hang2,yesterday,x,false,1\n\
             thing,书,shu1,2026-12-13T18:00:00Z,shu1,true,3\n",
        )
        .unwrap();
        let pre = preview(&d, &p).unwrap();
        assert_eq!(pre.reviews_to_add, 1);
        let lines: Vec<(usize, &str)> = pre.rejected.iter().map(|r| (r.line, r.reason.as_str())).collect();
        assert_eq!(lines[0], (3, "rating 7 is not 1 to 4"));
        assert_eq!(lines[1].0, 4);
        assert!(lines[1].1.starts_with("reviewed_at “yesterday”"));
        assert_eq!(lines[2].0, 5);
        apply(&d, &pre).unwrap();
        // A review without a status record makes the item a learning card.
        let ai = &by_hanzi(&d, "爱").unwrap()[0];
        assert_eq!(progress::status_of(&d, ai).unwrap(), Status::Learning);
    }

    #[test]
    fn imported_keys_have_no_control_characters() {
        let item = ItemRow {
            kind: "char".into(),
            hanzi: "爱\u{1b}[31m".into(),
            pinyin: "ai4\u{1b}[2J".into(),
            status: "known".into(),
            status_changed_at: "2026-01-01T00:00:00Z".into(),
            due_at: None,
            stability: None,
            difficulty: None,
        };
        let key = check_item(&item, ("items".into(), 1)).unwrap().key;
        assert_eq!((key.hanzi.as_str(), key.pinyin.as_str()), ("爱[31m", "ai4[2j"));
    }

    #[test]
    fn rows_for_entries_not_in_the_dictionary_are_skipped() {
        let d = crate::testutil::dict();
        let dir = crate::testutil::temp_dir();
        let p = dir.join("progress.csv");
        fs::write(
            &p,
            "kind,hanzi,pinyin,status,status_changed_at,due_at,stability,difficulty\n\
             char,爱,ai4,known,2026-01-01T00:00:00Z,,,\n\
             char,爱,ai1,known,2026-01-01T00:00:00Z,,,\n\
             word,不存在,bu4 cun2 zai4,learning,2026-01-01T00:00:00Z,,,\n",
        )
        .unwrap();
        let pre = preview(&d, &p).unwrap();
        assert_eq!(pre.statuses_to_update, 1);
        let lines: Vec<(usize, &str)> = pre.rejected.iter().map(|r| (r.line, r.reason.as_str())).collect();
        assert_eq!(
            lines,
            [
                (3, "爱 has no reading ai1 in the dictionary"),
                (4, "不存在 is not in the dictionary")
            ]
        );
        assert_eq!(size_warning(&p), None);
    }

    #[test]
    fn newer_status_wins() {
        let d = crate::testutil::dict();
        let ai = &by_hanzi(&d, "爱").unwrap()[0];
        set_status(&d, ai, Status::Known, 1_900_000_000).unwrap();
        let dir = crate::testutil::temp_dir();
        let p = dir.join("progress.csv");
        fs::write(
            &p,
            "kind,hanzi,pinyin,status,status_changed_at,due_at,stability,difficulty\n\
             char,爱,ai4,learning,2026-01-01T00:00:00Z,,,\n\
             char,书,shu1,known,2026-01-01T00:00:00Z,,,\n",
        )
        .unwrap();
        let pre = preview(&d, &p).unwrap();
        assert_eq!((pre.statuses_to_update, pre.items_matching), (1, 1));
        apply(&d, &pre).unwrap();
        assert_eq!(progress::status_of(&d, ai).unwrap(), Status::Known);
    }

    #[test]
    fn the_kind_comes_from_the_dictionary() {
        let d = crate::testutil::dict();
        let dir = crate::testutil::temp_dir();
        let (items, reviews) = (dir.join("progress.csv"), dir.join("reviews.csv"));
        fs::write(
            &items,
            "kind,hanzi,pinyin,status,status_changed_at\n\
             word,爱,ai4,learning,2026-01-01T00:00:00Z\n\
             char,银行,yin2 hang2,known,2026-01-01T00:00:00Z\n",
        )
        .unwrap();
        // The same review twice, once with the wrong kind: one review.
        fs::write(
            &reviews,
            "kind,hanzi,pinyin,reviewed_at,typed,correct,rating\n\
             char,爱,ai4,2026-01-02T00:00:00Z,ai4,true,3\n\
             word,爱,ai4,2026-01-02T00:00:00Z,ai4,true,3\n",
        )
        .unwrap();
        let pre = preview(&d, &dir).unwrap();
        assert!(pre.rejected.is_empty(), "{:?}", pre.rejected);
        assert_eq!((pre.reviews_to_add, pre.reviews_present), (1, 1));
        apply(&d, &pre).unwrap();
        let kinds: Vec<(String, String)> =
            d.db.prepare("SELECT hanzi, kind FROM items ORDER BY hanzi")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
        assert_eq!(
            kinds,
            [("爱".to_string(), "char".to_string()), ("银行".into(), "word".into())]
        );
        // 爱 is also an HSK word, so it counts in both.
        assert_eq!(progress::totals(&d).unwrap(), [(0, 1), (1, 1)]);
    }

    #[test]
    fn times_in_the_future_are_rejected() {
        let d = crate::testutil::dict();
        let dir = crate::testutil::temp_dir();
        let p = dir.join("reviews.csv");
        let soon = time::format(time::now() + 3600);
        fs::write(
            &p,
            format!(
                "kind,hanzi,pinyin,reviewed_at,typed,correct,rating\n\
                 char,爱,ai4,9999-12-31T23:59:59Z,ai4,true,4\n\
                 char,爱,ai4,{soon},ai4,true,3\n"
            ),
        )
        .unwrap();
        let pre = preview(&d, &p).unwrap();
        // An hour ahead is a clock a little off, not a date in the future.
        assert_eq!(pre.reviews_to_add, 1);
        let lines: Vec<(usize, &str)> = pre.rejected.iter().map(|r| (r.line, r.reason.as_str())).collect();
        assert_eq!(lines, [(2, "reviewed_at 9999-12-31T23:59:59Z is in the future")]);
    }

    #[test]
    fn a_change_made_after_the_preview_stays() {
        let d = crate::testutil::dict();
        let dir = crate::testutil::temp_dir();
        let p = dir.join("progress.csv");
        fs::write(
            &p,
            "kind,hanzi,pinyin,status,status_changed_at\n\
             char,爱,ai4,learning,2026-01-01T00:00:00Z\n",
        )
        .unwrap();
        let pre = preview(&d, &p).unwrap();
        assert_eq!(pre.statuses_to_update, 1);
        let ai = &by_hanzi(&d, "爱").unwrap()[0];
        set_status(&d, ai, Status::Known, time::now()).unwrap();
        apply(&d, &pre).unwrap();
        assert_eq!(progress::status_of(&d, ai).unwrap(), Status::Known);
    }
}
