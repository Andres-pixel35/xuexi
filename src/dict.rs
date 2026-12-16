//! `dictionary.db`: built by setup, read-only afterwards, can be rebuilt.

use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::error::{Result, err};

/// Bump when the schema changes, so an old database asks for a new setup.
pub const SCHEMA_VERSION: u32 = 3;

pub const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

-- One row per character or word and reading.
CREATE TABLE entries (
    id        INTEGER PRIMARY KEY, -- in default ranking order: HSK level, length, pinyin
    simp      TEXT NOT NULL,
    trad      TEXT NOT NULL,
    pinyin    TEXT NOT NULL,    -- identity form: ai4 ren5
    display   TEXT NOT NULL,    -- àiren
    toneless  TEXT NOT NULL,    -- ai ren
    sort_key  TEXT NOT NULL,    -- see pinyin::sort_key
    kind      INTEGER NOT NULL, -- 1 character, 2 word
    len       INTEGER NOT NULL, -- characters in simp
    hsk_char  INTEGER,          -- level of the character (1-6, 7 = 7-9)
    hsk_word  INTEGER,          -- level of the word with this reading
    hsk       INTEGER,          -- the lower of the two
    word_type TEXT,
    gloss     TEXT NOT NULL,    -- short meaning for lists
    defs      TEXT NOT NULL,    -- CC-CEDICT definitions, one per line
    measure   TEXT,             -- measure words, one per line: 本 běn
    english   TEXT NOT NULL     -- all English text, for search
);
CREATE INDEX entries_simp ON entries (simp);
CREATE INDEX entries_trad ON entries (trad);
CREATE INDEX entries_toneless ON entries (toneless);
CREATE INDEX entries_sort ON entries (sort_key, simp);
CREATE INDEX entries_hsk ON entries (hsk);
CREATE VIRTUAL TABLE entries_fts USING fts5 (
    english, content = 'entries', content_rowid = 'id',
    tokenize = 'porter unicode61 remove_diacritics 2'
);

-- The columns filters need, narrow so that joining thousands of ids is fast.
CREATE TABLE entry_meta (id INTEGER PRIMARY KEY, kind INTEGER NOT NULL, hsk_char INTEGER, hsk_word INTEGER);
-- Each single meaning, normalised (see build::meaning_terms), for exact English matches.
CREATE TABLE meanings (term TEXT NOT NULL, id INTEGER NOT NULL);
CREATE INDEX meanings_term ON meanings (term);

CREATE TABLE chars (
    char    TEXT PRIMARY KEY,
    radical TEXT,
    strokes INTEGER,
    hsk     INTEGER
) WITHOUT ROWID;

-- hanzidict readings and senses of each character.
CREATE TABLE readings (char TEXT NOT NULL, pinyin TEXT NOT NULL);
CREATE INDEX readings_char ON readings (char);
CREATE TABLE senses (
    char    TEXT NOT NULL,
    pinyin  TEXT NOT NULL,
    pos     TEXT NOT NULL,
    english TEXT NOT NULL,
    main    INTEGER NOT NULL  -- 1: HanziDict's own; 0: 汉典, behind 'more'
);
CREATE INDEX senses_char ON senses (char);

-- Tatoeba sentences, converted to simplified.
-- One row per distinct sentence; en holds up to three translations, one per line.
CREATE TABLE sentences (id INTEGER PRIMARY KEY, zh TEXT NOT NULL, pinyin TEXT NOT NULL, en TEXT NOT NULL, author TEXT NOT NULL);

-- Make Me a Hanzi: JSON with strokes (SVG paths) and medians.
CREATE TABLE strokes (char TEXT PRIMARY KEY, data TEXT NOT NULL);
";

/// The core connection: `user.db` (progress, read-write) as `main`, with
/// `dictionary.db` attached read-only as `dict`. Table names are unique
/// across the two, so queries name tables without a schema.
pub struct Dict {
    pub db: Connection,
}

impl Dict {
    /// Opens `user` (created if missing; `None` for a throw-away one in
    /// memory) and attaches the dictionary at `dict`.
    pub fn open(dict: &Path, user: Option<&Path>) -> Result<Dict> {
        match check(dict) {
            Health::Ready(_) => {}
            Health::Missing => return Err(err(NOT_SET_UP)),
            health => {
                return Err(err(format!("{} Run `xuexi setup` to rebuild it.", health.describe())));
            }
        }
        let db = match user {
            Some(path) => open_user(path)?,
            None => Connection::open_in_memory_with_flags(flags())?,
        };
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute("ATTACH DATABASE ?1 AS dict", [file_uri(dict)])?;
        crate::progress::migrate(&db)?;
        Ok(Dict { db })
    }

    /// Opens the files in the standard places.
    pub fn open_default() -> Result<Dict> {
        Dict::open(&crate::paths::dictionary_db(), Some(&crate::paths::user_db()))
    }
}

const NOT_SET_UP: &str = "The dictionary is not set up yet. Run `xuexi setup` to download and build it.";

fn flags() -> OpenFlags {
    OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
}

/// Opens (or creates) the progress file, with a message that names it when it cannot be used.
/// A damaged file is left as it is: it holds the user's progress.
fn open_user(path: &Path) -> Result<Connection> {
    let shown = crate::paths::tilde(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            err(format!(
                "The folder {} could not be created: {}.",
                crate::paths::tilde(parent),
                crate::error::without_os_code(&e.to_string())
            ))
        })?;
    }
    let open = || -> rusqlite::Result<Connection> {
        let db = Connection::open_with_flags(path, flags())?;
        // Reading the schema is the first real read: a file that is not a database fails here.
        db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))?;
        Ok(db)
    };
    let db = open().map_err(|e| {
        let why = match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::NotADatabase) => "it is not a database, or it is damaged".to_string(),
            Some(rusqlite::ErrorCode::DatabaseCorrupt) => "it is damaged".to_string(),
            Some(rusqlite::ErrorCode::CannotOpen) => "check that it is a file you are allowed to read and write".to_string(),
            _ => e.to_string(),
        };
        err(format!(
            "Your progress file {shown} could not be opened: {why}.\nIt was left as it is. To start over, move it somewhere else; \
             you can then import your last export, if you have one."
        ))
    })?;
    Ok(db)
}

/// What is at the dictionary's path.
pub enum Health {
    Missing,
    /// There is a file, but it cannot be used. The text says why.
    Damaged(String),
    /// Built by another version of xuexi, with another schema.
    Outdated,
    Ready(Info),
}

pub struct Info {
    /// Unix seconds.
    pub built_at: i64,
    /// Optional parts that setup had to leave out, as in "built without sentences".
    pub missing: Vec<&'static str>,
}

impl Health {
    /// One sentence for the user about a dictionary that is not ready.
    pub fn describe(&self) -> String {
        match self {
            Health::Missing => "The dictionary is not built yet.".into(),
            Health::Damaged(why) => format!("The dictionary file is damaged: {why}."),
            Health::Outdated => "The dictionary was built by another version of xuexi.".into(),
            Health::Ready(_) => "The dictionary is ready.".into(),
        }
    }
}

/// Checks the dictionary without changing it: that it is a database, built by this version,
/// with every table and some entries. It takes a few milliseconds, so every start can afford it.
pub fn check(path: &Path) -> Health {
    if !path.exists() {
        return Health::Missing;
    }
    if !path.is_file() {
        return Health::Damaged("it is not a file".into());
    }
    inspect(path).unwrap_or_else(|e| {
        Health::Damaged(match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::NotADatabase) => "it is not a database".into(),
            Some(rusqlite::ErrorCode::DatabaseCorrupt) => "its contents are broken".into(),
            _ => e.to_string(),
        })
    })
}

fn inspect(path: &Path) -> rusqlite::Result<Health> {
    let db = Connection::open_with_flags(
        file_uri(path),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let tables = db
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table'")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    if !tables.contains("meta") {
        return Ok(Health::Damaged("it is empty or is not a xuexi dictionary".into()));
    }
    let meta = |key: &str| -> rusqlite::Result<Option<String>> {
        db.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()
    };
    if meta("schema_version")? != Some(SCHEMA_VERSION.to_string()) {
        return Ok(Health::Outdated);
    }
    if let Some(table) = schema_tables().find(|t| !tables.contains(*t)) {
        return Ok(Health::Damaged(format!("the {table} table is missing")));
    }
    if db
        .query_row("SELECT 1 FROM entries LIMIT 1", [], |_| Ok(()))
        .optional()?
        .is_none()
    {
        return Ok(Health::Damaged("it has no entries".into()));
    }
    let mut missing = Vec::new();
    // Older dictionaries have no has_radicals key; they were built with radicals.
    for (key, what) in [
        ("has_sentences", "sentences"),
        ("has_strokes", "strokes"),
        ("has_radicals", "radicals of rare characters"),
    ] {
        if meta(key)?.as_deref() == Some("0") {
            missing.push(what);
        }
    }
    let built_at = meta("built_at")?.and_then(|v| v.parse().ok()).unwrap_or(0);
    Ok(Health::Ready(Info { built_at, missing }))
}

/// SQLite's own check of every page (`quick_check`). It reads the whole file, a fraction of a
/// second for the dictionary, so it only runs in setup or after something went wrong.
pub fn intact(path: &Path) -> bool {
    let check = || -> rusqlite::Result<bool> {
        let db = Connection::open_with_flags(
            file_uri(path),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )?;
        let first: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        Ok(first == "ok")
    };
    check().unwrap_or(false)
}

/// After a "damaged" error: finds which file is damaged and says what to do about it.
pub fn diagnose() -> Option<String> {
    let dict = crate::paths::dictionary_db();
    let user = crate::paths::user_db();
    if !intact(&dict) {
        Some("The dictionary file is damaged. Run `xuexi setup` to rebuild it; your progress is not touched.".into())
    } else if user.is_file() && !intact(&user) {
        Some(format!(
            "Your progress file {} is damaged. Keep a copy of it, then move it somewhere else to start over, \
             and import your last export, if you have one.",
            crate::paths::tilde(&user)
        ))
    } else {
        None
    }
}

/// The table names in `SCHEMA`, so the check cannot fall out of step with it.
fn schema_tables() -> impl Iterator<Item = &'static str> {
    SCHEMA.lines().filter_map(|line| {
        let rest = line
            .strip_prefix("CREATE TABLE ")
            .or_else(|| line.strip_prefix("CREATE VIRTUAL TABLE "))?;
        rest.split([' ', '(']).next()
    })
}

/// A read-only `file:` URI for SQLite, with the path percent-encoded.
fn file_uri(path: &Path) -> String {
    let mut out = String::from("file:");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out.push_str("?mode=ro");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{fixture_path, temp_dir};

    #[test]
    fn health_of_good_and_broken_files() {
        let dir = temp_dir();
        assert!(matches!(check(&dir.join("none.db")), Health::Missing));
        assert!(matches!(check(&dir), Health::Damaged(_)));

        let garbage = dir.join("garbage.db");
        std::fs::write(
            &garbage,
            "not a database, just text that is long enough to fill a page header",
        )
        .unwrap();
        assert!(matches!(check(&garbage), Health::Damaged(why) if why == "it is not a database"));

        let empty = dir.join("empty.db");
        std::fs::write(&empty, "").unwrap();
        assert!(matches!(check(&empty), Health::Damaged(_)));

        // The fixture has no sentences, strokes or radicals.
        let Health::Ready(info) = check(fixture_path()) else {
            panic!("the fixture should be ready")
        };
        assert_eq!(info.missing, ["sentences", "strokes", "radicals of rare characters"]);

        let old = dir.join("old.db");
        std::fs::copy(fixture_path(), &old).unwrap();
        Connection::open(&old)
            .unwrap()
            .execute("UPDATE meta SET value = '0' WHERE key = 'schema_version'", [])
            .unwrap();
        assert!(matches!(check(&old), Health::Outdated));

        let cut = dir.join("cut.db");
        std::fs::copy(fixture_path(), &cut).unwrap();
        Connection::open(&cut)
            .unwrap()
            .execute("DROP TABLE strokes", [])
            .unwrap();
        assert!(matches!(check(&cut), Health::Damaged(why) if why == "the strokes table is missing"));
        assert!(Dict::open(&cut, None).is_err());
    }

    #[test]
    fn every_table_is_checked() {
        let tables: Vec<_> = schema_tables().collect();
        assert!(tables.contains(&"entries_fts") && tables.contains(&"strokes") && tables.len() == 10);
    }

    #[test]
    fn a_damaged_progress_file_is_named_and_kept() {
        let dir = temp_dir();
        let user = dir.join("user.db");
        let text = "my progress, not a database, but long enough to look like a page".repeat(10);
        std::fs::write(&user, &text).unwrap();
        let e = Dict::open(fixture_path(), Some(&user)).err().unwrap().to_string();
        assert!(
            e.starts_with("Your progress file") && e.contains("It was left as it is"),
            "{e}"
        );
        assert_eq!(std::fs::read_to_string(&user).unwrap(), text);
    }
}
