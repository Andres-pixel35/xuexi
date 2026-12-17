//! One search box for Chinese, pinyin or English.

use std::sync::OnceLock;

use ferrous_opencc::OpenCC;
use ferrous_opencc::config::BuiltinConfig;

use crate::dict::Dict;
use crate::entry::{self, COLUMNS, Entry, Filter};
use crate::error::Result;
use crate::pinyin::{self, PinyinMatch, QuerySyllable};
use crate::text::{self, is_han};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    Chinese,
    Pinyin,
    English,
    /// Dictionary words found inside Chinese text that matched nothing whole.
    WordsInText,
}

#[derive(Debug, Clone)]
pub struct Group {
    pub kind: GroupKind,
    /// `Pinyin he, any tone`, `English “he”`.
    pub label: String,
    /// Ids of the matches the filter lets through, best first. Load a page
    /// of them with `load`.
    pub hits: Vec<i64>,
    /// Ids of the matches the filter hides, best first.
    pub hidden: Vec<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct Results {
    /// The query after cleaning.
    pub query: String,
    pub groups: Vec<Group>,
}

impl Results {
    pub fn visible(&self) -> usize {
        self.groups.iter().map(|g| g.hits.len()).sum()
    }

    pub fn hidden(&self) -> usize {
        self.groups.iter().map(|g| g.hidden.len()).sum()
    }
}

/// The entries for some ids, in the same order.
pub fn load(dict: &Dict, ids: &[i64]) -> Result<Vec<Entry>> {
    // An id that is not there (it cannot happen with one dictionary) is skipped, not a crash.
    ids.iter()
        .filter_map(|id| entry::by_id(dict, *id).transpose())
        .collect()
}

fn t2s() -> Option<&'static OpenCC> {
    static CC: OnceLock<Option<OpenCC>> = OnceLock::new();
    CC.get_or_init(|| OpenCC::from_config(BuiltinConfig::T2s).ok()).as_ref()
}

/// Converts traditional characters to simplified, phrase-aware (OpenCC).
pub fn to_simplified(s: &str) -> String {
    t2s().map_or_else(|| s.to_string(), |cc| cc.convert(s))
}

pub fn search(dict: &Dict, raw: &str, filter: &Filter) -> Result<Results> {
    let query = text::clean(raw);
    let mut res = Results {
        query: query.clone(),
        groups: Vec::new(),
    };
    if query.is_empty() {
        return Ok(res);
    }
    let mut push = |kind, label: String, (hits, hidden): (Vec<i64>, Vec<i64>)| {
        if !hits.is_empty() || !hidden.is_empty() {
            res.groups.push(Group {
                kind,
                label,
                hits,
                hidden,
            });
        }
    };
    if query.chars().any(is_han) {
        let found = (
            chinese(dict, &query, filter, true)?,
            chinese(dict, &query, filter, false)?,
        );
        if found.0.is_empty() && found.1.is_empty() {
            let words = words_in_text(dict, &query)?.iter().map(|e| e.id).collect();
            push(
                GroupKind::WordsInText,
                "Words in this text, in order".into(),
                (words, Vec::new()),
            );
        } else {
            push(GroupKind::Chinese, format!("Chinese {query}"), found);
        }
        return Ok(res);
    }
    if let Some(q) = pinyin::parse_query(&query) {
        let label = pinyin_label(&q);
        push(GroupKind::Pinyin, label, pinyin_matches(dict, &q, filter)?);
    }
    let found = (
        english(dict, &query, filter, true)?,
        english(dict, &query, filter, false)?,
    );
    push(GroupKind::English, format!("English “{query}”"), found);
    Ok(res)
}

/// `Pinyin he, any tone`, `Pinyin yī`, `Pinyin nǐ hao`.
fn pinyin_label(q: &[QuerySyllable]) -> String {
    let shown: Vec<String> = q
        .iter()
        .map(|s| pinyin::mark(&s.letters, s.tone.unwrap_or(5)))
        .collect();
    let mut label = format!("Pinyin {}", shown.join(" "));
    if q.iter().all(|s| s.tone.is_none()) {
        label.push_str(", any tone");
    }
    label
}

/// `filter` as SQL on `entry_meta m`, or its negation.
fn filter_sql(filter: &Filter, visible: bool) -> String {
    let f = filter.sql_on("m.");
    if visible { f } else { format!("NOT ({f})") }
}

fn ids(dict: &Dict, sql: &str, params: &[&dyn rusqlite::ToSql]) -> Result<Vec<i64>> {
    let mut stmt = dict.db.prepare_cached(sql)?;
    let rows = stmt
        .query_map(params, |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(rows)
}

/// Exact match, then words starting with the text, then words containing it;
/// within each, the id order: lower HSK level, then shorter word.
fn chinese(dict: &Dict, query: &str, filter: &Filter, visible: bool) -> Result<Vec<i64>> {
    let simp = to_simplified(query);
    // In SQLite's binary order every string starting with `simp` sorts
    // between `simp` and `simp` followed by the highest code point.
    let upper = format!("{simp}\u{10FFFF}");
    // Scanning the simp index (simp and id only) keeps the substring test fast.
    let sql = format!(
        "SELECT e.id FROM entries e INDEXED BY entries_simp JOIN entry_meta m ON m.id = e.id
         WHERE (instr(e.simp, ?1) > 0 OR e.simp = ?2) AND {}
         ORDER BY CASE WHEN e.simp = ?1 OR e.simp = ?2 THEN 0 WHEN e.simp > ?1 AND e.simp < ?3 THEN 1 ELSE 2 END, e.id",
        filter_sql(filter, visible)
    );
    ids(dict, &sql, &[&simp, &query, &upper])
}

/// Readings with exactly the query's syllables, then words that begin with
/// them. HSK entries come first, by level.
fn pinyin_matches(dict: &Dict, q: &[QuerySyllable], filter: &Filter) -> Result<(Vec<i64>, Vec<i64>)> {
    let toneless = pinyin::query_toneless(q);
    let lo = format!("{toneless} ");
    let hi = format!("{toneless}!");
    let sql = format!("SELECT {COLUMNS} FROM entries WHERE toneless = ?1 OR (toneless > ?2 AND toneless < ?3)");
    let mut stmt = dict.db.prepare_cached(&sql)?;
    let candidates = stmt
        .query_map([&toneless, &lo, &hi], Entry::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut all: Vec<(PinyinMatch, Entry)> = candidates
        .into_iter()
        .filter_map(|e| pinyin::match_query(&e.pinyin, q).map(|m| (m, e)))
        .collect();
    all.sort_by_key(|(m, e)| (e.hsk.is_none(), *m, e.id));
    let statuses = if filter.by_status() {
        crate::progress::statuses_by_id(dict)?
    } else {
        Default::default()
    };
    let status = |e: &Entry| statuses.get(&e.id).copied().unwrap_or(crate::progress::Status::New);
    let (hits, hidden): (Vec<_>, Vec<_>) = all
        .into_iter()
        .map(|(_, e)| e)
        .partition(|e| filter.allows(e) && filter.allows_status(status(e)));
    Ok((
        hits.iter().map(|e| e.id).collect(),
        hidden.iter().map(|e| e.id).collect(),
    ))
}

/// Entries whose English contains the words; those with a meaning that is
/// exactly the query (or `to` + the query) first.
fn english(dict: &Dict, query: &str, filter: &Filter, visible: bool) -> Result<Vec<i64>> {
    if !query.chars().any(char::is_alphanumeric) {
        return Ok(Vec::new());
    }
    let phrase = format!("\"{}\"", query.replace('"', "\"\""));
    let sql = format!(
        "SELECT m.id FROM entries_fts JOIN entry_meta m ON m.id = entries_fts.rowid
         WHERE entries_fts MATCH ?1 AND {}
         ORDER BY m.id NOT IN (SELECT id FROM meanings WHERE term = ?2), m.id",
        filter_sql(filter, visible)
    );
    ids(dict, &sql, &[&phrase, &query.to_lowercase()])
}

/// The dictionary words in a Chinese text, in order, taking the longest
/// match each time. The HSK filter does not hide any.
pub fn words_in_text(dict: &Dict, text: &str) -> Result<Vec<Entry>> {
    let simp: Vec<char> = to_simplified(text).chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < simp.len() {
        if !is_han(simp[i]) {
            i += 1;
            continue;
        }
        let mut step = 1;
        for len in (1..=8.min(simp.len() - i)).rev() {
            let word: String = simp[i..i + len].iter().collect();
            if let Some(best) = entry::by_hanzi(dict, &word)?.into_iter().next() {
                out.push(best);
                step = len;
                break;
            }
        }
        i += step;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simps(g: &Group) -> Vec<String> {
        load(&crate::testutil::dict(), &g.hits)
            .unwrap()
            .into_iter()
            .map(|e| e.simp)
            .collect()
    }

    fn run(q: &str) -> Results {
        search(&crate::testutil::dict(), q, &Filter::default()).unwrap()
    }

    #[test]
    fn pinyin_with_and_without_tone() {
        let r = run("yi1");
        assert_eq!(r.groups.len(), 1, "yi1 is not English");
        let g = &r.groups[0];
        assert_eq!(g.kind, GroupKind::Pinyin);
        // HSK characters, then HSK words by level, then the rest.
        // A reading that is only a surname comes after those with a meaning.
        assert_eq!(simps(g), ["一", "依", "一些", "一起", "医", "衣", "伊"]);
        assert_eq!(simps(&run("yī").groups[0]), simps(g));
        assert_eq!(simps(&run("ｙｉ１").groups[0]), simps(g));
        assert_eq!(simps(&run("yi1qi3").groups[0]), ["一起"]);
        assert_eq!(run("yi").groups[0].label, "Pinyin yi, any tone");
    }

    #[test]
    fn he_is_pinyin_and_english() {
        let r = run("he");
        assert_eq!(r.groups.len(), 2);
        assert_eq!(r.groups[0].label, "Pinyin he, any tone");
        assert_eq!(simps(&r.groups[0]), ["喝", "和", "喝", "河"]);
        assert_eq!(r.groups[1].label, "English “he”");
        assert_eq!(simps(&r.groups[1]), ["他"]);
    }

    #[test]
    fn chinese_simplified_and_traditional() {
        assert_eq!(simps(&run("学").groups[0]), ["学"]);
        assert_eq!(simps(&run("學").groups[0]), ["学"]);
        assert_eq!(simps(&run("⼈").groups[0]), ["人", "爱人"]);
        assert_eq!(simps(&run("爱").groups[0]), ["爱", "爱好", "爱人", "爱情", "可爱"]);
    }

    #[test]
    fn english_exact_first() {
        let r = run("book");
        assert_eq!(r.groups.len(), 1);
        assert_eq!(simps(&r.groups[0]), ["书", "本"]);
    }

    #[test]
    fn words_in_a_sentence() {
        let r = run("我喜欢学中文");
        assert_eq!(r.groups[0].kind, GroupKind::WordsInText);
        assert_eq!(simps(&r.groups[0]), ["我", "喜欢", "学", "中文"]);
    }

    #[test]
    fn filter_hides_and_reports() {
        let filter = Filter {
            levels: [1].into(),
            ..Filter::default()
        };
        let r = search(&crate::testutil::dict(), "爱情", &filter).unwrap();
        assert_eq!(r.visible(), 0);
        assert_eq!(
            load(&crate::testutil::dict(), &r.groups[0].hidden).unwrap()[0].simp,
            "爱情"
        );
    }

    #[test]
    fn nothing() {
        assert!(run("zzzz").groups.is_empty());
        assert!(run("  ").groups.is_empty());
    }
}

#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn timing() {
        let d = crate::dict::Dict::open_default().unwrap();
        for q in ["to", "a", "he", "学", "我喜欢学中文", "yi"] {
            let t = std::time::Instant::now();
            let r = super::search(&d, q, &Default::default()).unwrap();
            println!("{q}: {:?} {}", t.elapsed(), r.visible());
        }
        let t = std::time::Instant::now();
        let mut stmt =
            d.db.prepare("SELECT rowid FROM entries_fts WHERE entries_fts MATCH '\"to\"'")
                .unwrap();
        let n = stmt.query_map([], |r| r.get::<_, i64>(0)).unwrap().count();
        println!("fts ids only: {:?} {n}", t.elapsed());
        let t = std::time::Instant::now();
        let mut stmt =
            d.db.prepare("SELECT id, simp, kind, hsk_char, hsk_word FROM entries")
                .unwrap();
        let n = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            })
            .unwrap()
            .count();
        println!("meta scan: {:?} {n}", t.elapsed());
        let t = std::time::Instant::now();
        let _ = super::to_simplified("學");
        println!("opencc: {:?}", t.elapsed());
    }
}
