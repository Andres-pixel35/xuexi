//! Reading entries and their details from the dictionary.

use std::collections::BTreeSet;

use rusqlite::{Row as SqlRow, params};

use crate::dict::Dict;
use crate::error::Result;
use crate::progress::Status;

pub const STATUSES: [Status; 3] = [Status::New, Status::Learning, Status::Known];

/// One character or word with one reading: what lists show.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub simp: String,
    pub trad: String,
    /// Identity form, `ai4 ren5`.
    pub pinyin: String,
    /// `àiren`
    pub display: String,
    pub is_char: bool,
    pub len: usize,
    pub hsk_char: Option<u8>,
    pub hsk_word: Option<u8>,
    /// The level a row is labelled with: the lower of the two, or in a list filtered by level
    /// the one that let the entry through (`Filter::relabel`).
    pub hsk: Option<u8>,
    pub gloss: String,
    pub sort_key: String,
}

/// Columns read by `Entry::from_row`, in order.
pub const COLUMNS: &str = "id, simp, trad, pinyin, display, kind, len, hsk_char, hsk_word, hsk, gloss, sort_key";

impl Entry {
    pub fn from_row(r: &SqlRow) -> rusqlite::Result<Entry> {
        Ok(Entry {
            id: r.get(0)?,
            simp: r.get(1)?,
            trad: r.get(2)?,
            pinyin: r.get(3)?,
            display: r.get(4)?,
            is_char: r.get::<_, i64>(5)? == 1,
            len: r.get::<_, i64>(6)? as usize,
            hsk_char: r.get(7)?,
            hsk_word: r.get(8)?,
            hsk: r.get(9)?,
            gloss: r.get(10)?,
            sort_key: r.get(11)?,
        })
    }
}

/// `HSK 1` … `HSK 6`, `HSK 7-9`.
pub fn level_name(level: u8) -> String {
    if level >= 7 {
        "HSK 7-9".into()
    } else {
        format!("HSK {level}")
    }
}

/// Short form for narrow columns: `1` … `6`, `7-9`.
pub fn level_short(level: u8) -> String {
    if level >= 7 { "7-9".into() } else { level.to_string() }
}

/// What the HSK filter lets through. No level ticked means every level, plus the entries
/// outside HSK when `outside_hsk` is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub levels: BTreeSet<u8>,
    pub chars: bool,
    pub words: bool,
    /// Entries with no HSK level show (only when no level is ticked).
    pub outside_hsk: bool,
    /// The statuses that show: new, learning, known. An entry with no progress record is new.
    pub statuses: [bool; 3],
}

impl Default for Filter {
    fn default() -> Self {
        Filter {
            levels: BTreeSet::new(),
            chars: true,
            words: true,
            outside_hsk: true,
            statuses: [true; 3],
        }
    }
}

impl Filter {
    /// A one-character entry matches if the character or the word of the same
    /// spelling is in a ticked level. Statuses are not checked here: they are in `user.db`,
    /// so `sql_on` tests them and `allows_status` takes a status read from there.
    pub fn allows(&self, e: &Entry) -> bool {
        let kind_ok = if e.is_char { self.chars } else { self.words };
        let level_ok = (self.levels.is_empty() && (self.outside_hsk || e.hsk.is_some()))
            || e.hsk_char.is_some_and(|l| self.levels.contains(&l))
            || e.hsk_word.is_some_and(|l| self.levels.contains(&l));
        kind_ok && level_ok
    }

    /// Sets `hsk` to the lowest ticked level the entry is in, so a row filtered to 7-9 does not
    /// read `HSK 5`. With no level ticked, or none matching, it stays as it is.
    pub fn relabel(&self, e: &mut Entry) {
        let ticked = [e.hsk_char, e.hsk_word]
            .into_iter()
            .flatten()
            .filter(|l| self.levels.contains(l))
            .min();
        e.hsk = ticked.or(e.hsk);
    }

    pub fn allows_status(&self, status: Status) -> bool {
        self.statuses[status as usize]
    }

    /// Shows only these statuses; none given shows every status.
    pub fn set_statuses(&mut self, shown: &[Status]) {
        self.statuses = STATUSES.map(|s| shown.is_empty() || shown.contains(&s));
    }

    /// True when some status is left out.
    pub fn by_status(&self) -> bool {
        self.statuses != [true; 3]
    }

    /// The same filter, whatever the status. My list keeps its own statuses.
    pub fn any_status(&self) -> Filter {
        Filter {
            statuses: [true; 3],
            ..self.clone()
        }
    }

    /// The same test as SQL, on columns `id`, `kind`, `hsk_char` and `hsk_word`
    /// of the table that `prefix` names (such as `m.`), statuses included.
    pub fn sql_on(&self, prefix: &str) -> String {
        let mut parts = Vec::new();
        match (self.chars, self.words) {
            (true, false) => parts.push(format!("{prefix}kind = 1")),
            (false, true) => parts.push(format!("{prefix}kind = 2")),
            (false, false) => parts.push("0".to_string()),
            (true, true) => {}
        }
        if !self.levels.is_empty() {
            let list = self.levels.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
            parts.push(format!(
                "(coalesce({prefix}hsk_char IN ({list}), 0) OR coalesce({prefix}hsk_word IN ({list}), 0))"
            ));
        } else if !self.outside_hsk {
            parts.push(format!(
                "({prefix}hsk_char IS NOT NULL OR {prefix}hsk_word IS NOT NULL)"
            ));
        }
        if self.by_status() {
            parts.push(self.status_sql(prefix));
        }
        if parts.is_empty() {
            "1".into()
        } else {
            parts.join(" AND ")
        }
    }

    /// The status test on `{prefix}id`. The few entries with a progress record are found
    /// once, through `items`; every other entry is new.
    fn status_sql(&self, prefix: &str) -> String {
        let pick = |shown: bool| {
            STATUSES
                .iter()
                .filter(|s| self.allows_status(**s) == shown)
                .map(|s| format!("'{}'", s.as_str()))
                .collect::<Vec<_>>()
                .join(", ")
        };
        // CROSS JOIN keeps SQLite on the short `items` table, looking each one up by `simp`.
        let ids = "SELECT e.id FROM items i CROSS JOIN entries e ON e.simp = i.hanzi AND e.pinyin = i.pinyin";
        if self.allows_status(Status::New) {
            // Every entry but those recorded with a status that is left out.
            format!("{prefix}id NOT IN ({ids} WHERE i.status IN ({}))", pick(false))
        } else if self.statuses == [false; 3] {
            "0".into()
        } else {
            format!("{prefix}id IN ({ids} WHERE i.status IN ({}))", pick(true))
        }
    }

    /// `new`, `learning and known` (with `joiner` " and "): the statuses that show.
    pub fn describe_statuses(&self, joiner: &str) -> String {
        let names: Vec<&str> = STATUSES
            .iter()
            .filter(|s| self.allows_status(**s))
            .map(|s| s.as_str())
            .collect();
        match names.as_slice() {
            [] => "no status".into(),
            [one] => one.to_string(),
            [rest @ .., last] => format!("{}{joiner}{last}", rest.join(", ")),
        }
    }

    /// `all levels`, `all + outside HSK`, `1, 3, 5`; with `· characters` or `· words` when only
    /// one kind shows, and the statuses when some are left out.
    pub fn describe(&self) -> String {
        let mut s = if self.levels.is_empty() && self.outside_hsk {
            "all + outside HSK".to_string()
        } else if self.levels.is_empty() {
            "all levels".to_string()
        } else {
            self.levels
                .iter()
                .map(|l| level_short(*l))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match (self.chars, self.words) {
            (true, false) => s.push_str(" · characters"),
            (false, true) => s.push_str(" · words"),
            _ => {}
        }
        if self.by_status() {
            s.push_str(" · ");
            s.push_str(&self.describe_statuses(" and "));
        }
        s
    }

    /// Reads `1,3,5` or `7-9` (also `7`). Returns `None` on a bad level.
    pub fn parse_levels(text: &str) -> Option<BTreeSet<u8>> {
        let mut out = BTreeSet::new();
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let level = match part {
                "7-9" | "7" | "8" | "9" => 7,
                p => p.parse::<u8>().ok().filter(|l| (1..=6).contains(l))?,
            };
            out.insert(level);
        }
        Some(out)
    }
}

pub fn by_id(dict: &Dict, id: i64) -> Result<Option<Entry>> {
    let sql = format!("SELECT {COLUMNS} FROM entries WHERE id = ?1");
    let mut stmt = dict.db.prepare_cached(&sql)?;
    let mut rows = stmt.query_map([id], Entry::from_row)?;
    Ok(rows.next().transpose()?)
}

/// Entries spelled exactly `hanzi`, simplified or traditional (any traditional
/// form, through OpenCC), best reading first.
pub fn by_hanzi(dict: &Dict, hanzi: &str) -> Result<Vec<Entry>> {
    let simplified = crate::search::to_simplified(hanzi);
    let sql = format!(
        "SELECT {COLUMNS} FROM entries WHERE simp = ?1 OR trad = ?1 OR simp = ?2
         ORDER BY simp != ?1, (defs = ''), id"
    );
    let mut stmt = dict.db.prepare_cached(&sql)?;
    let rows = stmt
        .query_map([hanzi, &simplified], Entry::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Everything the entry screen and `show` print.
#[derive(Debug, Clone)]
pub struct Details {
    pub word_type: Option<String>,
    /// CC-CEDICT definitions.
    pub defs: Vec<String>,
    pub measure: Vec<String>,
    pub radical: Option<String>,
    pub strokes: Option<u32>,
    /// Character senses of this reading, grouped by word type, in order.
    pub senses: Vec<(String, Vec<String>)>,
    /// 汉典 senses, shown behind "more".
    pub more_senses: Vec<(String, Vec<String>)>,
}

pub fn details(dict: &Dict, entry: &Entry) -> Result<Details> {
    let (word_type, defs, measure): (Option<String>, String, Option<String>) = dict.db.query_row(
        "SELECT word_type, defs, measure FROM entries WHERE id = ?1",
        [entry.id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let lines = |s: &str| {
        s.lines()
            .map(str::to_string)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
    };
    let mut d = Details {
        word_type,
        defs: lines(&defs),
        measure: measure.as_deref().map(lines).unwrap_or_default(),
        radical: None,
        strokes: None,
        senses: Vec::new(),
        more_senses: Vec::new(),
    };
    if entry.is_char {
        if let Some((radical, strokes)) = char_info(dict, &entry.simp)? {
            d.radical = radical;
            d.strokes = strokes;
        }
        let all = senses(dict, &entry.simp, Some(&entry.pinyin))?;
        for (_, pos, en, main) in all {
            let target = if main { &mut d.senses } else { &mut d.more_senses };
            push_grouped(target, pos, en);
        }
    }
    Ok(d)
}

fn push_grouped(groups: &mut Vec<(String, Vec<String>)>, pos: String, en: String) {
    match groups.iter_mut().find(|(p, _)| *p == pos) {
        Some((_, list)) => {
            if !list.contains(&en) {
                list.push(en);
            }
        }
        None => groups.push((pos, vec![en])),
    }
}

pub fn char_info(dict: &Dict, ch: &str) -> Result<Option<(Option<String>, Option<u32>)>> {
    let mut stmt = dict
        .db
        .prepare_cached("SELECT radical, strokes FROM chars WHERE char = ?1")?;
    let mut rows = stmt.query_map([ch], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.next().transpose()?)
}

/// hanzidict senses of a character: (reading, word type, English, main).
/// With `reading`, only that reading's.
pub fn senses(dict: &Dict, ch: &str, reading: Option<&str>) -> Result<Vec<(String, String, String, bool)>> {
    let mut stmt = dict.db.prepare_cached(
        "SELECT pinyin, pos, english, main FROM senses WHERE char = ?1 AND (?2 IS NULL OR pinyin = ?2) ORDER BY rowid",
    )?;
    let rows = stmt
        .query_map(params![ch, reading], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// All readings of a character: hanzidict's, then any other in the dictionary.
pub fn readings(dict: &Dict, ch: &str) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let mut stmt = dict
        .db
        .prepare_cached("SELECT pinyin FROM readings WHERE char = ?1 ORDER BY rowid")?;
    for r in stmt.query_map([ch], |r| r.get::<_, String>(0))? {
        let r = r?;
        if !out.contains(&r) {
            out.push(r);
        }
    }
    let mut stmt = dict
        .db
        .prepare_cached("SELECT pinyin FROM entries WHERE simp = ?1 ORDER BY sort_key")?;
    for r in stmt.query_map([ch], |r| r.get::<_, String>(0))? {
        let r = r?;
        if !out.contains(&r) {
            out.push(r);
        }
    }
    Ok(out)
}

/// Words that contain `simp` (itself included), by HSK level then length.
pub fn words_containing(dict: &Dict, simp: &str, limit: usize) -> Result<Vec<Entry>> {
    let sql = format!(
        "SELECT {COLUMNS} FROM entries WHERE instr(simp, ?1) > 0 AND defs != ''
         ORDER BY coalesce(hsk_word, hsk, 99), len, sort_key LIMIT ?2"
    );
    let mut stmt = dict.db.prepare_cached(&sql)?;
    let rows = stmt
        .query_map(params![simp, limit as i64], Entry::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sentence {
    pub zh: String,
    pub pinyin: String,
    /// One or more translations, one per line.
    pub en: String,
    pub author: String,
}

/// Sentences containing `text` (a plain text match), shortest first.
pub fn sentences(dict: &Dict, text: &str, limit: usize) -> Result<Vec<Sentence>> {
    let mut stmt = dict.db.prepare_cached(
        "SELECT zh, pinyin, en, author FROM sentences WHERE instr(zh, ?1) > 0 ORDER BY length(zh), id LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![text, limit as i64], |r| {
            Ok(Sentence {
                zh: r.get(0)?,
                pinyin: r.get(1)?,
                en: r.get(2)?,
                author: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The full list, as the filter shows it: sorted by pinyin, then tone.
pub fn list(dict: &Dict, filter: &Filter, offset: usize, limit: usize) -> Result<Vec<Entry>> {
    let cols = COLUMNS
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {cols} FROM entries e INDEXED BY entries_sort JOIN entry_meta m ON m.id = e.id
         WHERE {} ORDER BY e.sort_key, e.simp LIMIT ?1 OFFSET ?2",
        filter.sql_on("m.")
    );
    let mut stmt = dict.db.prepare_cached(&sql)?;
    let mut rows = stmt
        .query_map(
            params![limit.min(i64::MAX as usize) as i64, offset as i64],
            Entry::from_row,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.iter_mut().for_each(|e| filter.relabel(e));
    Ok(rows)
}

/// How many entries the filter shows.
pub fn count(dict: &Dict, filter: &Filter) -> Result<usize> {
    let sql = format!("SELECT count(*) FROM entry_meta m WHERE {}", filter.sql_on("m."));
    Ok(dict.db.query_row(&sql, [], |r| r.get::<_, i64>(0))? as usize)
}

#[cfg(test)]
mod list_tests {
    use super::*;

    #[test]
    fn a_status_filter_with_new_leaves_out_the_others() {
        let d = crate::testutil::dict();
        let ai = by_hanzi(&d, "爱").unwrap().remove(0);
        crate::progress::set_status(&d, &ai, Status::Learning, 1).unwrap();
        let mut f = Filter::default();
        f.set_statuses(&[Status::New]);
        let new = list(&d, &f, 0, usize::MAX).unwrap();
        assert!(!new.is_empty() && new.iter().all(|e| e.id != ai.id));
        f.set_statuses(&[Status::New, Status::Learning]);
        assert!(list(&d, &f, 0, usize::MAX).unwrap().iter().any(|e| e.id == ai.id));
        f.set_statuses(&[]);
        assert!(!f.by_status());
    }

    #[test]
    fn a_level_filter_labels_rows_with_the_level_that_matched() {
        let d = crate::testutil::dict();
        // 行 is level 3 as a character and 7-9 as the word háng.
        let hang = |levels: &[u8]| {
            let f = Filter {
                levels: levels.iter().copied().collect(),
                ..Filter::default()
            };
            let all = list(&d, &f, 0, usize::MAX).unwrap();
            all.into_iter()
                .find(|e| e.pinyin == "hang2" && e.simp == "行")
                .unwrap()
                .hsk
        };
        assert_eq!(hang(&[]), Some(3));
        assert_eq!(hang(&[7]), Some(7));
        assert_eq!(hang(&[3, 7]), Some(3));
    }

    #[test]
    fn full_list_order_and_filter() {
        let d = crate::testutil::dict();
        let all = list(&d, &Filter::default(), 0, usize::MAX).unwrap();
        assert_eq!(all.len(), count(&d, &Filter::default()).unwrap());
        let pos = |s: &str| all.iter().position(|e| e.simp == s).unwrap();
        // āi ya before ài; ǚ after u.
        assert!(pos("哎呀") < pos("爱"));
        assert!(pos("哎") < pos("哎呀"));
        assert!(pos("唉") < pos("爱"), "same reading: by code point");
        let f = Filter {
            levels: [1, 3, 5].into(),
            ..Filter::default()
        };
        let some = list(&d, &f, 0, usize::MAX).unwrap();
        assert!(!some.is_empty());
        assert!(some.iter().all(|e| f.allows(e)));
        assert!(
            some.iter()
                .all(|e| [e.hsk_char, e.hsk_word].iter().flatten().any(|l| [1, 3, 5].contains(l)))
        );
        assert_eq!(some.len(), count(&d, &f).unwrap());
        let chars = Filter {
            words: false,
            ..Filter::default()
        };
        assert!(list(&d, &chars, 0, usize::MAX).unwrap().iter().all(|e| e.is_char));
        // Paging gives the same order.
        assert_eq!(list(&d, &Filter::default(), 3, 2).unwrap(), all[3..5]);
        // Without the entries outside HSK: SQL and `allows` agree, and some were hidden.
        let hsk = Filter {
            outside_hsk: false,
            ..Filter::default()
        };
        let in_hsk = list(&d, &hsk, 0, usize::MAX).unwrap();
        assert!(!in_hsk.is_empty() && in_hsk.len() < all.len());
        assert!(in_hsk.iter().all(|e| e.hsk.is_some()));
        assert_eq!(in_hsk.len(), all.iter().filter(|e| hsk.allows(e)).count());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_levels() {
        assert_eq!(
            Filter::parse_levels("1,3,5").unwrap().into_iter().collect::<Vec<_>>(),
            [1, 3, 5]
        );
        assert_eq!(
            Filter::parse_levels("7-9").unwrap().into_iter().collect::<Vec<_>>(),
            [7]
        );
        assert!(Filter::parse_levels("0").is_none());
        assert!(Filter::parse_levels("x").is_none());
    }

    #[test]
    fn details_of_a_character() {
        let d = crate::testutil::dict();
        let ai = &by_hanzi(&d, "爱").unwrap()[0];
        let det = details(&d, ai).unwrap();
        assert_eq!(det.radical.as_deref(), Some("爫"));
        assert_eq!(det.strokes, Some(10));
        assert_eq!(
            det.senses[0],
            ("verb".to_string(), vec!["to love; to be fond of".to_string()])
        );
        assert_eq!(det.senses[1].0, "noun");
        assert_eq!(det.more_senses.len(), 1);
        // Traditional spelling finds it too.
        assert_eq!(by_hanzi(&d, "愛").unwrap()[0].simp, "爱");
        assert_eq!(readings(&d, "喝").unwrap(), ["he1", "he4", "ye4"]);
        let words: Vec<String> = words_containing(&d, "爱", 10)
            .unwrap()
            .into_iter()
            .map(|e| e.simp)
            .collect();
        assert_eq!(words, ["爱", "爱好", "爱人", "可爱", "爱情"]);
    }

    /// The status filter in SQL (full list, count, Chinese and English search) and in Rust
    /// (pinyin search) agrees with the statuses read one by one, for every mix of statuses.
    #[test]
    fn status_filter() {
        use crate::progress::{Status, set_status, status_of};
        let d = crate::testutil::dict();
        let first = |h: &str| by_hanzi(&d, h).unwrap().remove(0);
        set_status(&d, &first("爱"), Status::Learning, 0).unwrap();
        set_status(&d, &first("爱情"), Status::Known, 0).unwrap();
        // A record that went back to new is still new.
        set_status(&d, &first("爱好"), Status::Learning, 0).unwrap();
        set_status(&d, &first("爱好"), Status::New, 1).unwrap();
        let all = list(&d, &Filter::default(), 0, usize::MAX).unwrap();
        for mask in 0..8u8 {
            let f = Filter {
                statuses: [mask & 1 != 0, mask & 2 != 0, mask & 4 != 0],
                ..Filter::default()
            };
            let want: Vec<&Entry> = all
                .iter()
                .filter(|e| f.allows_status(status_of(&d, e).unwrap()))
                .collect();
            let got = list(&d, &f, 0, usize::MAX).unwrap();
            assert_eq!(got.iter().collect::<Vec<_>>(), want, "{:?}", f.statuses);
            assert_eq!(count(&d, &f).unwrap(), want.len());
            for q in ["爱", "ai", "love"] {
                for g in crate::search::search(&d, q, &f).unwrap().groups {
                    for id in &g.hits {
                        let e = by_id(&d, *id).unwrap().unwrap();
                        assert!(f.allows_status(status_of(&d, &e).unwrap()), "{q} {:?}", f.statuses);
                    }
                    for id in &g.hidden {
                        let e = by_id(&d, *id).unwrap().unwrap();
                        assert!(!f.allows_status(status_of(&d, &e).unwrap()), "{q} {:?}", f.statuses);
                    }
                }
            }
        }
    }
}
