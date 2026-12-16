//! Where setup downloads its data from. GitHub sources are pinned to a
//! commit, so their content cannot change under us. CC-CEDICT and Tatoeba
//! publish one rolling export and no checksums, so the latest is used.

pub struct Source {
    /// File name in the download cache.
    pub file: &'static str,
    pub url: &'static str,
    /// Refuse anything larger: a guard against a broken or hostile server.
    pub max_bytes: u64,
}

const MB: u64 = 1024 * 1024;

pub const HANZIDICT_CHARACTERS: Source = Source {
    file: "hanzidict-characters.csv",
    url: "https://raw.githubusercontent.com/sinobaba/hanzidict/9bbe0b0cce38e8efa4dca74ea263268b9e6af895/data/characters.csv",
    max_bytes: 20 * MB,
};
pub const HANZIDICT_READINGS: Source = Source {
    file: "hanzidict-pronunciations.csv",
    url: "https://raw.githubusercontent.com/sinobaba/hanzidict/9bbe0b0cce38e8efa4dca74ea263268b9e6af895/data/char_pronunciations.csv",
    max_bytes: 20 * MB,
};
pub const HANZIDICT_GLOSSES: Source = Source {
    file: "hanzidict-glosses.csv",
    url: "https://raw.githubusercontent.com/sinobaba/hanzidict/9bbe0b0cce38e8efa4dca74ea263268b9e6af895/data/glosses.csv",
    max_bytes: 50 * MB,
};
pub const CEDICT: Source = Source {
    file: "cedict_1_0_ts_utf-8_mdbg.txt.gz",
    url: "https://www.mdbg.net/chinese/export/cedict/cedict_1_0_ts_utf-8_mdbg.txt.gz",
    max_bytes: 50 * MB,
};
// 汉字.csv and 词汇.csv, percent-encoded.
pub const HSK_CHARACTERS: Source = Source {
    file: "hsk-characters.csv",
    url: "https://raw.githubusercontent.com/ofou/hsk/14d4612ed99766f1385bd49730aabf8a96dc145f/%E6%B1%89%E5%AD%97.csv",
    max_bytes: 10 * MB,
};
pub const HSK_WORDS: Source = Source {
    file: "hsk-words.csv",
    url: "https://raw.githubusercontent.com/ofou/hsk/14d4612ed99766f1385bd49730aabf8a96dc145f/%E8%AF%8D%E6%B1%87.csv",
    max_bytes: 10 * MB,
};
pub const TATOEBA_CMN: Source = Source {
    file: "cmn_sentences_detailed.tsv.bz2",
    url: "https://downloads.tatoeba.org/exports/per_language/cmn/cmn_sentences_detailed.tsv.bz2",
    max_bytes: 100 * MB,
};
pub const TATOEBA_LINKS: Source = Source {
    file: "cmn-eng_links.tsv.bz2",
    url: "https://downloads.tatoeba.org/exports/per_language/cmn/cmn-eng_links.tsv.bz2",
    max_bytes: 100 * MB,
};
pub const TATOEBA_ENG: Source = Source {
    file: "eng_sentences_detailed.tsv.bz2",
    url: "https://downloads.tatoeba.org/exports/per_language/eng/eng_sentences_detailed.tsv.bz2",
    max_bytes: 300 * MB,
};
/// Pinyin for Chinese sentences, as Tatoeba shows it (one tar file with every language's
/// transcriptions; only Mandarin's Latin ones are read).
pub const TATOEBA_TRANSCRIPTIONS: Source = Source {
    file: "transcriptions.tar.bz2",
    url: "https://downloads.tatoeba.org/exports/transcriptions.tar.bz2",
    max_bytes: 100 * MB,
};
pub const STROKES: Source = Source {
    file: "makemeahanzi-graphics.txt",
    url: "https://raw.githubusercontent.com/skishore/makemeahanzi/bddc96d41bef78427ed0e034e9f7e31d71fd1b92/graphics.txt",
    max_bytes: 100 * MB,
};
pub const UNIHAN: Source = Source {
    file: "Unihan-17.0.0.zip",
    url: "https://www.unicode.org/Public/17.0.0/ucd/Unihan.zip",
    max_bytes: 50 * MB,
};
pub const CJK_RADICALS: Source = Source {
    file: "CJKRadicals-17.0.0.txt",
    url: "https://www.unicode.org/Public/17.0.0/ucd/CJKRadicals.txt",
    max_bytes: MB,
};
