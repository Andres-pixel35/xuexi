//! `user.db`: statuses, cards and review history. Never touched by setup.
//!
//! A card's state is always derived from its status record and its review
//! history (`derive`), both live and after an import, so an export, a fresh
//! import and a new export give identical files.

use std::sync::OnceLock;

use fsrs::{FSRS, MemoryState};
use rusqlite::{Connection, OptionalExtension, params};

use crate::dict::Dict;
use crate::entry::Entry;
use crate::error::{Result, err};

const USER_SCHEMA_VERSION: i64 = 1;

const USER_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
-- One row per character or word (and reading) that has ever left 'new'.
CREATE TABLE IF NOT EXISTS items (
    kind              TEXT NOT NULL CHECK (kind IN ('char', 'word')),
    hanzi             TEXT NOT NULL,
    pinyin            TEXT NOT NULL,
    status            TEXT NOT NULL CHECK (status IN ('new', 'learning', 'known')),
    status_changed_at INTEGER NOT NULL,
    due_at            INTEGER,
    stability         REAL,
    difficulty        REAL,
    stability_fast    REAL,
    PRIMARY KEY (hanzi, pinyin)
);
CREATE INDEX IF NOT EXISTS items_due ON items (due_at) WHERE due_at IS NOT NULL;
CREATE TABLE IF NOT EXISTS reviews (
    kind        TEXT NOT NULL,
    hanzi       TEXT NOT NULL,
    pinyin      TEXT NOT NULL,
    reviewed_at INTEGER NOT NULL,
    typed       TEXT NOT NULL,
    correct     INTEGER NOT NULL,
    rating      INTEGER NOT NULL CHECK (rating BETWEEN 1 AND 4),
    UNIQUE (kind, hanzi, pinyin, reviewed_at)
);
CREATE INDEX IF NOT EXISTS reviews_item ON reviews (hanzi, pinyin, reviewed_at);
";

pub fn migrate(db: &Connection) -> Result<()> {
    let version: i64 = db.query_row("PRAGMA main.user_version", [], |r| r.get(0))?;
    if version > USER_SCHEMA_VERSION {
        return Err(err(
            "Your progress file was written by a newer xuexi. Update xuexi to use it.",
        ));
    }
    db.execute_batch(USER_SCHEMA)?;
    db.execute_batch(&format!("PRAGMA main.user_version = {USER_SCHEMA_VERSION}"))?;
    Ok(())
}

pub const DAY: i64 = 86_400;
/// FSRS's target: show a card again when recall has dropped to 90%.
const DESIRED_RETENTION: f32 = 0.9;
/// A card becomes known when its stability reaches this many days.
const KNOWN_STABILITY: f32 = 21.0;
/// Marking known by hand schedules the first review this far ahead.
const MANUAL_KNOWN_DAYS: i64 = 30;

fn fsrs() -> &'static FSRS {
    static F: OnceLock<FSRS> = OnceLock::new();
    F.get_or_init(FSRS::default)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    New,
    Learning,
    Known,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::New => "new",
            Status::Learning => "learning",
            Status::Known => "known",
        }
    }

    pub fn parse(s: &str) -> Option<Status> {
        match s.trim() {
            "new" => Some(Status::New),
            "learning" => Some(Status::Learning),
            "known" => Some(Status::Known),
            _ => None,
        }
    }
}

/// Identifies an item the same way in the database and in exports.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    pub kind: &'static str,
    pub hanzi: String,
    pub pinyin: String,
}

impl Key {
    pub fn of(e: &Entry) -> Key {
        Key {
            kind: if e.is_char { "char" } else { "word" },
            hanzi: e.simp.clone(),
            pinyin: e.pinyin.clone(),
        }
    }

    pub fn kind_from(s: &str) -> Option<&'static str> {
        match s.trim() {
            "char" => Some("char"),
            "word" => Some("word"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    pub reviewed_at: i64,
    pub typed: String,
    pub correct: bool,
    /// 1 Again, 2 Hard, 3 Good, 4 Easy.
    pub rating: u8,
}

/// What derive() produces and `items` stores.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub status: Status,
    pub status_changed_at: i64,
    pub due_at: Option<i64>,
    pub memory: Option<MemoryState>,
}

/// Replays the history: the memory state after the reviews, and the status
/// and due time that follow from the last event. `record` is the stored
/// status and when it last changed.
pub fn derive(record: (Status, i64), reviews: &[Review]) -> Result<Card> {
    let (mut status, mut changed_at) = record;
    let mut memory: Option<MemoryState> = None;
    let mut last: Option<(i64, f32)> = None; // (reviewed_at, interval in days)
    for r in reviews {
        let elapsed = last.map_or(0.0, |(t, _)| ((r.reviewed_at - t).max(0) as f32) / DAY as f32);
        let next = fsrs().next_states_with_elapsed_days(memory, DESIRED_RETENTION, elapsed)?;
        let state = match r.rating {
            1 => next.again,
            2 => next.hard,
            3 => next.good,
            _ => next.easy,
        };
        memory = Some(state.memory);
        last = Some((r.reviewed_at, state.interval));
        // Reviews before the status record are already part of it.
        if r.reviewed_at >= changed_at {
            let before = status;
            if r.rating == 1 && status == Status::Known {
                status = Status::Learning;
            } else if status != Status::New && state.memory.stability >= KNOWN_STABILITY {
                status = Status::Known;
            }
            if status != before {
                changed_at = r.reviewed_at;
            }
        }
    }
    let due_at = match (status, last) {
        (Status::New, _) => None,
        // The last event is a review: FSRS decides.
        (_, Some((t, interval))) if t >= changed_at => Some(t + ((interval * DAY as f32).round() as i64).max(1)),
        (Status::Learning, _) => Some(changed_at),
        (Status::Known, _) => Some(changed_at + MANUAL_KNOWN_DAYS * DAY),
    };
    Ok(Card {
        status,
        status_changed_at: changed_at,
        due_at,
        memory,
    })
}

fn reviews_of(db: &Connection, key: &Key) -> Result<Vec<Review>> {
    let mut stmt = db.prepare_cached(
        "SELECT reviewed_at, typed, correct, rating FROM reviews WHERE hanzi = ?1 AND pinyin = ?2
         ORDER BY reviewed_at",
    )?;
    let rows = stmt
        .query_map(params![key.hanzi, key.pinyin], |r| {
            Ok(Review {
                reviewed_at: r.get(0)?,
                typed: r.get(1)?,
                correct: r.get(2)?,
                rating: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The stored status record of an item.
pub fn record(db: &Connection, key: &Key) -> Result<Option<(Status, i64)>> {
    let row: Option<(String, i64)> = db
        .query_row(
            "SELECT status, status_changed_at FROM items WHERE hanzi = ?1 AND pinyin = ?2",
            params![key.hanzi, key.pinyin],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.map(|(s, t)| (Status::parse(&s).unwrap_or(Status::New), t)))
}

/// Recomputes an item's card from its record and history, and stores it.
pub fn recompute(db: &Connection, key: &Key, record: (Status, i64)) -> Result<Card> {
    let card = derive(record, &reviews_of(db, key)?)?;
    db.execute(
        "INSERT INTO items (kind, hanzi, pinyin, status, status_changed_at, due_at, stability, difficulty, stability_fast)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (hanzi, pinyin) DO UPDATE SET kind = ?1, status = ?4, status_changed_at = ?5, due_at = ?6,
             stability = ?7, difficulty = ?8, stability_fast = ?9",
        params![
            key.kind,
            key.hanzi,
            key.pinyin,
            card.status.as_str(),
            card.status_changed_at,
            card.due_at,
            card.memory.map(|m| m.stability),
            card.memory.map(|m| m.difficulty),
            card.memory.map(|m| m.stability_fast),
        ],
    )?;
    Ok(card)
}

/// `l`, `k`, `n`: learning creates a card due now; known schedules the
/// first review in 30 days; new takes the card out of review but keeps its
/// history. Setting the status it already has changes nothing.
pub fn set_status(dict: &Dict, entry: &Entry, status: Status, now: i64) -> Result<Card> {
    let key = Key::of(entry);
    let current = record(&dict.db, &key)?;
    let record = match current {
        Some((s, t)) if s == status => (s, t),
        None if status == Status::New => return derive((Status::New, now), &[]),
        _ => (status, now),
    };
    recompute(&dict.db, &key, record)
}

pub fn status_of(dict: &Dict, entry: &Entry) -> Result<Status> {
    Ok(record(&dict.db, &Key::of(entry))?.map_or(Status::New, |(s, _)| s))
}

/// Records a review and reschedules the card.
pub fn review(dict: &Dict, entry: &Entry, r: &Review) -> Result<Card> {
    let key = Key::of(entry);
    let rec = record(&dict.db, &key)?.unwrap_or((Status::Learning, r.reviewed_at));
    let tx = dict.db.unchecked_transaction()?;
    tx.execute(
        "INSERT OR IGNORE INTO reviews (kind, hanzi, pinyin, reviewed_at, typed, correct, rating)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            key.kind,
            key.hanzi,
            key.pinyin,
            r.reviewed_at,
            r.typed,
            r.correct,
            r.rating
        ],
    )?;
    let card = recompute(&tx, &key, rec)?;
    tx.commit()?;
    Ok(card)
}

/// The stored status record of an entry: its status and when it changed.
pub fn record_of(dict: &Dict, entry: &Entry) -> Result<Option<(Status, i64)>> {
    record(&dict.db, &Key::of(entry))
}

/// Takes back a review (`t`, "I mistyped"). The stored record already
/// includes the review's effect (a lapse makes a known card learning), so
/// `before` is the record from before the review, as `record_of` gave it.
pub fn undo_review(dict: &Dict, entry: &Entry, reviewed_at: i64, before: (Status, i64)) -> Result<Card> {
    let key = Key::of(entry);
    let rec = before;
    let tx = dict.db.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM reviews WHERE kind = ?1 AND hanzi = ?2 AND pinyin = ?3 AND reviewed_at = ?4",
        params![key.kind, key.hanzi, key.pinyin, reviewed_at],
    )?;
    let card = recompute(&tx, &key, rec)?;
    tx.commit()?;
    Ok(card)
}

/// Cards due at `now`, earliest first.
pub fn due(dict: &Dict, now: i64) -> Result<Vec<Entry>> {
    let cols = crate::entry::COLUMNS
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {cols} FROM items i JOIN entries e ON e.simp = i.hanzi AND e.pinyin = i.pinyin
         WHERE i.due_at IS NOT NULL AND i.due_at <= ?1 AND i.status != 'new' ORDER BY i.due_at, e.id"
    );
    let mut stmt = dict.db.prepare_cached(&sql)?;
    let rows = stmt
        .query_map([now], Entry::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// When the next card is due after `now`, if any.
pub fn next_due(dict: &Dict, now: i64) -> Result<Option<i64>> {
    Ok(dict.db.query_row(
        "SELECT min(due_at) FROM items WHERE due_at > ?1 AND status != 'new'",
        [now],
        |r| r.get(0),
    )?)
}

/// Entries that are learning or known, as the filter and statuses allow,
/// sorted like the full list.
pub fn my_list(dict: &Dict, filter: &crate::entry::Filter, statuses: &[Status]) -> Result<Vec<(Entry, Status)>> {
    let cols = crate::entry::COLUMNS
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let wanted: Vec<String> = statuses.iter().map(|s| format!("'{}'", s.as_str())).collect();
    let sql = format!(
        "SELECT {cols}, i.status FROM items i
         JOIN entries e ON e.simp = i.hanzi AND e.pinyin = i.pinyin
         JOIN entry_meta m ON m.id = e.id
         WHERE i.status IN ({}) AND {} ORDER BY e.sort_key, e.simp",
        if wanted.is_empty() {
            "''".to_string()
        } else {
            wanted.join(", ")
        },
        filter.sql_on("m.")
    );
    let mut stmt = dict.db.prepare_cached(&sql)?;
    let mut rows = stmt
        .query_map([], |r| {
            let status: String = r.get(12)?;
            Ok((Entry::from_row(r)?, Status::parse(&status).unwrap_or(Status::New)))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.iter_mut().for_each(|(e, _)| filter.relabel(e));
    Ok(rows)
}

/// Statuses of many entries at once, by entry id. Entries not listed are new.
pub fn statuses(dict: &Dict, entries: &[Entry]) -> Result<std::collections::HashMap<i64, Status>> {
    let mut out = std::collections::HashMap::new();
    let mut stmt = dict
        .db
        .prepare_cached("SELECT status FROM items WHERE hanzi = ?1 AND pinyin = ?2")?;
    for e in entries {
        let s: Option<String> = stmt.query_row(params![e.simp, e.pinyin], |r| r.get(0)).optional()?;
        if let Some(s) = s.and_then(|s| Status::parse(&s)) {
            out.insert(e.id, s);
        }
    }
    Ok(out)
}

/// Every recorded status, by entry id. Entries not listed are new.
pub fn statuses_by_id(dict: &Dict) -> Result<std::collections::HashMap<i64, Status>> {
    let mut stmt = dict.db.prepare_cached(
        "SELECT e.id, i.status FROM items i CROSS JOIN entries e ON e.simp = i.hanzi AND e.pinyin = i.pinyin",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, s)| Some((id, Status::parse(&s)?)))
        .collect())
}

/// One HSK level's line on the Progress screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LevelCount {
    pub level: u8,
    pub known: usize,
    pub learning: usize,
    pub in_level: usize,
}

/// Per HSK level: characters (a character counts by its best reading) or
/// words (the HSK word list, single-character words included).
pub fn level_counts(dict: &Dict, words: bool) -> Result<Vec<LevelCount>> {
    let sql = if words {
        "SELECT e.hsk_word, count(*),
                sum(i.status = 'known'), sum(i.status = 'learning')
         FROM entries e LEFT JOIN items i ON i.hanzi = e.simp AND i.pinyin = e.pinyin
         WHERE e.hsk_word IS NOT NULL GROUP BY e.hsk_word ORDER BY e.hsk_word"
    } else {
        "SELECT c.hsk, count(*), sum(best = 2), sum(best = 1) FROM chars c
         LEFT JOIN (SELECT hanzi, max(CASE status WHEN 'known' THEN 2 WHEN 'learning' THEN 1 ELSE 0 END) AS best
                    FROM items WHERE kind = 'char' GROUP BY hanzi) s ON s.hanzi = c.char
         WHERE c.hsk IS NOT NULL GROUP BY c.hsk ORDER BY c.hsk"
    };
    let mut stmt = dict.db.prepare_cached(sql)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(LevelCount {
                level: r.get(0)?,
                in_level: r.get::<_, i64>(1)? as usize,
                known: r.get::<_, Option<i64>>(2)?.unwrap_or(0) as usize,
                learning: r.get::<_, Option<i64>>(3)?.unwrap_or(0) as usize,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// (known, learning) for characters and for words, counted as `level_counts` does: a character
/// once, by its best reading; a word per reading, and a one-character word of the HSK list is both.
pub fn totals(dict: &Dict) -> Result<[(usize, usize); 2]> {
    let mut out = [(0, 0); 2];
    let mut stmt = dict.db.prepare_cached(
        "SELECT kind, best, count(*) FROM (
             SELECT kind, max(CASE status WHEN 'known' THEN 2 WHEN 'learning' THEN 1 ELSE 0 END) AS best
             FROM items WHERE kind = 'char' GROUP BY hanzi
             UNION ALL
             SELECT 'word', CASE i.status WHEN 'known' THEN 2 WHEN 'learning' THEN 1 ELSE 0 END
             FROM items i LEFT JOIN entries e ON e.simp = i.hanzi AND e.pinyin = i.pinyin
             WHERE i.kind = 'word' OR e.hsk_word IS NOT NULL)
         GROUP BY kind, best",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
    })?;
    for row in rows {
        let (kind, best, n) = row?;
        let slot = &mut out[usize::from(kind == "word")];
        match best {
            2 => slot.0 += n as usize,
            1 => slot.1 += n as usize,
            _ => {}
        }
    }
    Ok(out)
}

pub fn setting(dict: &Dict, key: &str) -> Option<String> {
    dict.db
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
        .ok()
}

pub fn set_setting(dict: &Dict, key: &str, value: &str) -> Result<()> {
    dict.db.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2",
        params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::by_hanzi;

    fn rev(t: i64, rating: u8) -> Review {
        Review {
            reviewed_at: t,
            typed: String::new(),
            correct: rating > 1,
            rating,
        }
    }

    #[test]
    fn statuses_and_due_times() {
        let d = crate::testutil::dict();
        let ai = &by_hanzi(&d, "爱").unwrap()[0];
        let t0 = 1_800_000_000;
        assert_eq!(status_of(&d, ai).unwrap(), Status::New);
        let c = set_status(&d, ai, Status::Learning, t0).unwrap();
        assert_eq!((c.status, c.due_at), (Status::Learning, Some(t0)));
        assert_eq!(due(&d, t0).unwrap().len(), 1);
        let c = set_status(&d, ai, Status::Known, t0 + 5).unwrap();
        assert_eq!(c.due_at, Some(t0 + 5 + 30 * DAY));
        let c = set_status(&d, ai, Status::New, t0 + 9).unwrap();
        assert_eq!(c.due_at, None);
        assert!(due(&d, t0 + 100 * DAY).unwrap().is_empty());
    }

    #[test]
    fn reviews_schedule_and_promote() {
        let d = crate::testutil::dict();
        let shu = &by_hanzi(&d, "书").unwrap()[0];
        let t0 = 1_800_000_000;
        set_status(&d, shu, Status::Learning, t0).unwrap();
        let c = review(&d, shu, &rev(t0 + 10, 3)).unwrap();
        assert_eq!(c.status, Status::Learning);
        assert!(c.due_at.unwrap() > t0 + DAY, "Good on a new card waits days");
        // Good answers at each due time make it known eventually.
        let mut card = c;
        let mut last_interval = 0;
        while card.status != Status::Known {
            let t = card.due_at.unwrap();
            card = review(&d, shu, &rev(t, 3)).unwrap();
            last_interval = card.due_at.unwrap() - t;
        }
        assert_eq!(card.status, Status::Known);
        assert!(card.memory.unwrap().stability >= KNOWN_STABILITY);
        // A failed known card returns to learning and comes back much sooner.
        let known = card.clone();
        let t = card.due_at.unwrap();
        let before = record_of(&d, shu).unwrap().unwrap();
        let card = review(&d, shu, &rev(t, 1)).unwrap();
        assert_eq!(card.status, Status::Learning);
        assert!(card.due_at.unwrap() - t < last_interval / 4);
        // Taking the lapse back ("I mistyped") restores the known card.
        assert_eq!(undo_review(&d, shu, t, before).unwrap(), known);
        let card = review(&d, shu, &rev(t, 1)).unwrap();
        // Replaying the stored history gives the stored card.
        let key = Key::of(shu);
        let again = derive((Status::Learning, t0), &reviews_of(&d.db, &key).unwrap()).unwrap();
        assert_eq!(again, card);
    }

    #[test]
    fn lists_and_counts() {
        let d = crate::testutil::dict();
        let t0 = 1_800_000_000;
        for (h, s) in [("爱", Status::Learning), ("书", Status::Known), ("银行", Status::Known)] {
            set_status(&d, &by_hanzi(&d, h).unwrap()[0], s, t0).unwrap();
        }
        let all = my_list(&d, &Default::default(), &[Status::Learning, Status::Known]).unwrap();
        let names: Vec<&str> = all.iter().map(|(e, _)| e.simp.as_str()).collect();
        assert_eq!(names, ["爱", "书", "银行"]);
        let known = my_list(&d, &Default::default(), &[Status::Known]).unwrap();
        assert_eq!(known.len(), 2);
        let chars = level_counts(&d, false).unwrap();
        assert_eq!(
            chars[0],
            LevelCount {
                level: 1,
                known: 1,
                learning: 1,
                in_level: 8
            }
        );
        let words = level_counts(&d, true).unwrap();
        assert_eq!(words.iter().find(|l| l.level == 3).unwrap().known, 1);
        // 爱 and 书 are one-character HSK words: each counts as a character and as a word.
        assert_eq!(totals(&d).unwrap(), [(1, 1), (2, 1)]);
        // Both readings of 行 marked: still one character, counted by the better one. Only háng is
        // in the word list, so only it counts as a word.
        for reading in by_hanzi(&d, "行").unwrap() {
            let status = if reading.pinyin == "hang2" {
                Status::Known
            } else {
                Status::Learning
            };
            set_status(&d, &reading, status, t0).unwrap();
        }
        assert_eq!(totals(&d).unwrap(), [(2, 1), (3, 1)]);
        // With everything marked in HSK, the top line for words adds up to the table.
        let in_table: usize = level_counts(&d, true)
            .unwrap()
            .iter()
            .map(|l| l.known + l.learning)
            .sum();
        assert_eq!(in_table, 4);
    }
}
