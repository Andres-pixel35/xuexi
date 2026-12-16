//! Pinyin: parsing, tone marks, sort keys and matching.
//!
//! Inside the app a reading is written the CC-CEDICT way, lower case, with
//! tone numbers and spaces: `ai4 ren5`. `ü` is written `v` (CC-CEDICT writes
//! `u:`), and 5 is the neutral tone.

use std::collections::HashSet;
use std::sync::OnceLock;

/// Every standard Mandarin syllable, with `ü` as `v`.
const SYLLABLES: &str = "a ai an ang ao \
ba bai ban bang bao bei ben beng bi bian biao bie bin bing bo bu \
ca cai can cang cao ce cen ceng cha chai chan chang chao che chen cheng chi chong chou chu chua chuai \
chuan chuang chui chun chuo ci cong cou cu cuan cui cun cuo \
da dai dan dang dao de dei den deng di dia dian diao die ding diu dong dou du duan dui dun duo \
e ei en eng er \
fa fan fang fei fen feng fiao fo fou fu \
ga gai gan gang gao ge gei gen geng gong gou gu gua guai guan guang gui gun guo \
ha hai han hang hao he hei hen heng hong hou hu hua huai huan huang hui hun huo \
ji jia jian jiang jiao jie jin jing jiong jiu ju juan jue jun \
ka kai kan kang kao ke kei ken keng kong kou ku kua kuai kuan kuang kui kun kuo \
la lai lan lang lao le lei leng li lia lian liang liao lie lin ling liu lo long lou lu luan lun luo lv lve \
ma mai man mang mao me mei men meng mi mian miao mie min ming miu mo mou mu \
na nai nan nang nao ne nei nen neng ni nian niang niao nie nin ning niu nong nou nu nuan nun nuo nv nve \
o ong ou \
pa pai pan pang pao pei pen peng pi pian piao pie pin ping po pou pu \
qi qia qian qiang qiao qie qin qing qiong qiu qu quan que qun \
ran rang rao re ren reng ri rong rou ru rua ruan rui run ruo \
sa sai san sang sao se sen seng sha shai shan shang shao she shei shen sheng shi shou shu shua shuai \
shuan shuang shui shun shuo si song sou su suan sui sun suo \
ta tai tan tang tao te tei teng ti tian tiao tie ting tong tou tu tuan tui tun tuo \
wa wai wan wang wei wen weng wo wu \
xi xia xian xiang xiao xie xin xing xiong xiu xu xuan xue xun \
ya yan yang yao ye yi yin ying yo yong you yu yuan yue yun \
za zai zan zang zao ze zei zen zeng zha zhai zhan zhang zhao zhe zhei zhen zheng zhi zhong zhou zhu \
zhua zhuai zhuan zhuang zhui zhun zhuo zi zong zou zu zuan zui zun zuo";

fn syllables() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| SYLLABLES.split_whitespace().collect())
}

/// Spellings people type for `lüe` and `nüe`.
fn canonical(letters: &str) -> &str {
    match letters {
        "lue" => "lve",
        "nue" => "nve",
        other => other,
    }
}

pub fn is_syllable(letters: &str) -> bool {
    syllables().contains(letters)
}

/// One syllable of a dictionary reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Syllable {
    /// Lower-case letters, `ü` as `v`.
    pub letters: String,
    /// 1 to 4, or 5 for the neutral tone.
    pub tone: u8,
}

/// A piece of a CC-CEDICT reading: a syllable, or anything else
/// (a Latin letter in `3C`, the `·` in a name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Syllable { syl: Syllable, capital: bool },
    Other(String),
}

/// Splits a CC-CEDICT reading such as `Zhong1 wen2` or `san1 C` into tokens.
pub fn tokens(reading: &str) -> Vec<Token> {
    reading
        .split_whitespace()
        .map(|raw| {
            let capital = raw.starts_with(|c: char| c.is_ascii_uppercase());
            let lower = raw.to_ascii_lowercase().replace("u:", "v");
            let (letters, tone) = match lower.char_indices().last() {
                Some((i, d @ '1'..='5')) => (&lower[..i], d as u8 - b'0'),
                _ => (lower.as_str(), 5),
            };
            let pinyin_like = !letters.is_empty() && letters.bytes().all(|b| b.is_ascii_lowercase());
            if pinyin_like && (lower.len() > letters.len() || is_syllable(letters)) {
                Token::Syllable {
                    syl: Syllable {
                        letters: letters.to_string(),
                        tone,
                    },
                    capital,
                }
            } else {
                Token::Other(raw.to_string())
            }
        })
        .collect()
}

/// The syllables of a reading, other tokens dropped.
pub fn syllables_of(reading: &str) -> Vec<Syllable> {
    tokens(reading)
        .into_iter()
        .filter_map(|t| match t {
            Token::Syllable { syl, .. } => Some(syl),
            Token::Other(_) => None,
        })
        .collect()
}

/// The identity form of a CC-CEDICT reading: lower case, `u:` as `v`.
pub fn normalize(reading: &str) -> String {
    reading
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
        .replace("u:", "v")
}

/// Toneless syllables joined by spaces, `ai ren`. Used for pinyin search.
pub fn toneless(reading: &str) -> String {
    syllables_of(reading)
        .iter()
        .map(|s| s.letters.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Sort key: syllable by syllable, letters first, then tone (1, 2, 3, 4,
/// neutral). `ü` (`v`) comes after `u`. Each syllable ends with `.`, which
/// sorts before letters, so a shorter reading comes before a longer one.
pub fn sort_key(reading: &str) -> String {
    let mut key = String::with_capacity(reading.len() + 4);
    for tok in tokens(reading) {
        match tok {
            Token::Syllable { syl, .. } => {
                key.push_str(&syl.letters);
                key.push((b'0' + syl.tone) as char);
            }
            Token::Other(s) => {
                let s = s.to_lowercase();
                if s.chars().all(|c| !c.is_alphanumeric()) {
                    continue;
                }
                // Digits and Latin letters (11区, 3C) sort after all pinyin.
                key.push('~');
                key.push_str(&s);
                key.push('5');
            }
        }
        key.push('.');
    }
    key
}

/// A reading with tone marks and no spaces between syllables: `ai4 ren5`
/// becomes `àiren`, `ke3 ai4` becomes `kě’ài`.
pub fn display(reading: &str) -> String {
    let mut out = String::with_capacity(reading.len() + 4);
    let mut prev_syllable = false;
    for tok in tokens(reading) {
        match tok {
            Token::Syllable { syl, capital } => {
                if prev_syllable && syl.letters.starts_with(['a', 'o', 'e']) {
                    out.push('’');
                }
                let marked = mark(&syl.letters, syl.tone);
                if capital {
                    let mut chars = marked.chars();
                    if let Some(first) = chars.next() {
                        out.extend(first.to_uppercase());
                        out.push_str(chars.as_str());
                    }
                } else {
                    out.push_str(&marked);
                }
                prev_syllable = true;
            }
            Token::Other(s) => {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&s);
                // Keep the next syllable apart from a dot or comma in a name.
                if s.chars().all(|c| !c.is_alphanumeric()) {
                    out.push(' ');
                    prev_syllable = false;
                } else {
                    prev_syllable = true;
                }
            }
        }
    }
    out.trim().to_string()
}

const MARKS: [(char, [char; 4]); 6] = [
    ('a', ['ā', 'á', 'ǎ', 'à']),
    ('e', ['ē', 'é', 'ě', 'è']),
    ('i', ['ī', 'í', 'ǐ', 'ì']),
    ('o', ['ō', 'ó', 'ǒ', 'ò']),
    ('u', ['ū', 'ú', 'ǔ', 'ù']),
    ('v', ['ǖ', 'ǘ', 'ǚ', 'ǜ']),
];

/// Puts the tone mark on one syllable: on `a` or `e`, on the `o` of `ou`,
/// otherwise on the last vowel.
pub fn mark(letters: &str, tone: u8) -> String {
    let plain = |c: char| if c == 'v' { 'ü' } else { c };
    if !(1..=4).contains(&tone) {
        return letters.chars().map(plain).collect();
    }
    let target = letters
        .find(['a', 'e'])
        .or_else(|| letters.find("ou"))
        .or_else(|| letters.rfind(['i', 'o', 'u', 'v']));
    let Some(target) = target else {
        // m, n, ng, hm, hng: put a combining mark on the first letter.
        let combining = ['\u{304}', '\u{301}', '\u{30C}', '\u{300}'][tone as usize - 1];
        let mut out = String::new();
        for (i, c) in letters.chars().enumerate() {
            out.push(c);
            if i == 0 {
                out.push(combining);
            }
        }
        return out;
    };
    letters
        .char_indices()
        .map(|(i, c)| {
            if i == target {
                MARKS
                    .iter()
                    .find(|(v, _)| *v == c)
                    .map_or(c, |(_, m)| m[tone as usize - 1])
            } else {
                plain(c)
            }
        })
        .collect()
}

/// Splits a marked vowel into its plain letter and tone.
fn unmark(c: char) -> Option<(char, u8)> {
    MARKS
        .iter()
        .find_map(|(v, marks)| marks.iter().position(|m| *m == c).map(|i| (*v, i as u8 + 1)))
}

/// One syllable of a pinyin query. `tone` is `None` when no tone was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuerySyllable {
    pub letters: String,
    pub tone: Option<u8>,
}

/// Parses typed pinyin: `yi1`, `yi`, `yī`, `ni3hao3`, `ni hao`, `lv4`,
/// `lü`, `xi'an`. Tone 0 is read as neutral (5). Returns `None` when the text
/// does not split into valid syllables.
pub fn parse_query(input: &str) -> Option<Vec<QuerySyllable>> {
    let lower = input.to_lowercase().replace("u:", "v").replace('ü', "v");
    let mut out = Vec::new();
    // Letters of the current run, each with the tone of its mark, if any.
    let mut run: Vec<(char, Option<u8>)> = Vec::new();
    for c in lower.chars() {
        match c {
            'a'..='z' => run.push((c, None)),
            '0'..='5' => {
                if run.is_empty() {
                    return None;
                }
                let mut syls = split_run(&run)?;
                let last = syls.last_mut()?;
                let tone = if c == '0' { 5 } else { c as u8 - b'0' };
                if last.tone.is_some_and(|t| t != tone) {
                    return None;
                }
                last.tone = Some(tone);
                out.append(&mut syls);
                run.clear();
            }
            ' ' | '\'' | '’' | '-' => {
                out.append(&mut split_run(&run)?);
                run.clear();
            }
            _ => match unmark(c) {
                Some((v, tone)) => run.push((v, Some(tone))),
                None => return None,
            },
        }
    }
    out.append(&mut split_run(&run)?);
    if out.is_empty() { None } else { Some(out) }
}

/// Splits a run of letters into the fewest valid syllables, preferring a
/// longer first syllable on a tie (`xian` stays one syllable).
fn split_run(run: &[(char, Option<u8>)]) -> Option<Vec<QuerySyllable>> {
    if run.is_empty() {
        return Some(Vec::new());
    }
    let n = run.len();
    let letters: String = run.iter().map(|(c, _)| *c).collect();
    // best[i]: fewest syllables for letters[i..], and the length of the first.
    let mut best: Vec<Option<(usize, usize)>> = vec![None; n + 1];
    best[n] = Some((0, 0));
    for i in (0..n).rev() {
        for len in (1..=6.min(n - i)).rev() {
            if !is_syllable(canonical(&letters[i..i + len])) {
                continue;
            }
            if let Some((count, _)) = best[i + len]
                && best[i].is_none_or(|(c, _)| count + 1 < c)
            {
                best[i] = Some((count + 1, len));
            }
        }
    }
    best[0]?;
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let (_, len) = best[i]?;
        let marks: Vec<u8> = run[i..i + len].iter().filter_map(|(_, t)| *t).collect();
        if marks.len() > 1 {
            return None;
        }
        out.push(QuerySyllable {
            letters: canonical(&letters[i..i + len]).to_string(),
            tone: marks.first().copied(),
        });
        i += len;
    }
    Some(out)
}

/// The query's syllables without tones, joined by spaces: compared with the
/// `toneless` column.
pub fn query_toneless(q: &[QuerySyllable]) -> String {
    q.iter().map(|s| s.letters.as_str()).collect::<Vec<_>>().join(" ")
}

/// How a reading matches a pinyin query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PinyinMatch {
    Exact,
    Prefix,
}

/// Compares a dictionary reading with a query: the same syllables (exact),
/// or starting with them (prefix). A query syllable without a tone matches
/// any tone.
pub fn match_query(reading: &str, q: &[QuerySyllable]) -> Option<PinyinMatch> {
    let syls = syllables_of(reading);
    if syls.len() < q.len() {
        return None;
    }
    let ok = syls
        .iter()
        .zip(q)
        .all(|(s, q)| s.letters == q.letters && q.tone.is_none_or(|t| t == s.tone));
    match (ok, syls.len() == q.len()) {
        (false, _) => None,
        (true, true) => Some(PinyinMatch::Exact),
        (true, false) => Some(PinyinMatch::Prefix),
    }
}

/// Checks a typed review answer against a reading. Spaces and apostrophes
/// are optional; tones are numbers or marks; a neutral syllable may carry `5`,
/// `0` or nothing.
pub fn answer_matches(typed: &str, reading: &str) -> bool {
    let mut input: Vec<(char, Option<u8>)> = Vec::new();
    let lower = typed.to_lowercase().replace("u:", "v").replace('ü', "v");
    for c in lower.chars() {
        match c {
            ' ' | '\'' | '’' | '-' => {}
            'a'..='z' | '0'..='9' => input.push((c, None)),
            _ => match unmark(c) {
                Some((v, t)) => input.push((v, Some(t))),
                None => return false,
            },
        }
    }
    let mut pos = 0;
    for syl in syllables_of(reading) {
        // `lue` is a common spelling of `lve`.
        let candidates: Vec<String> = match syl.letters.as_str() {
            "lve" => vec!["lve".into(), "lue".into()],
            "nve" => vec!["nve".into(), "nue".into()],
            l => vec![l.into()],
        };
        let Some(next) = candidates
            .iter()
            .find_map(|letters| match_syllable(&input, pos, letters, syl.tone))
        else {
            return false;
        };
        pos = next;
    }
    pos == input.len()
}

/// Matches one syllable at `pos`; returns the position after it.
fn match_syllable(input: &[(char, Option<u8>)], pos: usize, letters: &str, tone: u8) -> Option<usize> {
    let end = pos + letters.len();
    if end > input.len() {
        return None;
    }
    let slice = &input[pos..end];
    if !slice.iter().map(|(c, _)| *c).eq(letters.chars()) {
        return None;
    }
    let marks: Vec<u8> = slice.iter().filter_map(|(_, t)| *t).collect();
    let digit = input.get(end).and_then(|(c, _)| c.to_digit(10)).map(|d| d as u8);
    match (marks.as_slice(), digit) {
        ([m], None) => (*m == tone).then_some(end),
        ([], Some(d)) => {
            let d = if d == 0 { 5 } else { d };
            (d == tone).then_some(end + 1)
        }
        ([], None) => (tone == 5).then_some(end),
        _ => None,
    }
}

/// Converts pinyin written with marks (as in the HSK list, `yìqǐ`) into the
/// numbered form, `yi4 qi3`. Unmarked syllables become neutral.
pub fn numbered_from_marks(marked: &str) -> Option<String> {
    let q = parse_query(marked)?;
    Some(
        q.iter()
            .map(|s| format!("{}{}", s.letters, s.tone.unwrap_or(5)))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(s: &str) -> Vec<(String, Option<u8>)> {
        parse_query(s)
            .unwrap()
            .into_iter()
            .map(|s| (s.letters, s.tone))
            .collect()
    }

    #[test]
    fn display_forms() {
        assert_eq!(display("ai4 ren5"), "àiren");
        assert_eq!(display("ke3 ai4"), "kě’ài");
        assert_eq!(display("Zhong1 wen2"), "Zhōngwén");
        assert_eq!(display("lu:4"), "lǜ");
        assert_eq!(display("nu:3 er2"), "nǚ’ér");
        assert_eq!(display("xiu1 xi5"), "xiūxi");
        assert_eq!(display("yi1 dian3 r5"), "yīdiǎnr");
        assert_eq!(display("gui4"), "guì");
        assert_eq!(display("liu2"), "liú");
        assert_eq!(display("dou1"), "dōu");
        assert_eq!(display("san1 C"), "sān C");
    }

    #[test]
    fn sort_order() {
        let mut v = vec![
            "ai4", "ai1 ya1", "ai1", "an1", "a1 yi2", "ai4 hu4", "ai4 ren5", "lv4", "lu4", "luan4",
        ];
        v.sort_by_key(|r| sort_key(r));
        assert_eq!(
            v,
            [
                "a1 yi2", "ai1", "ai1 ya1", "ai4", "ai4 hu4", "ai4 ren5", "an1", "lu4", "luan4", "lv4"
            ]
        );
    }

    #[test]
    fn query_forms() {
        assert_eq!(q("yi1"), [("yi".into(), Some(1))]);
        assert_eq!(q("yī"), [("yi".into(), Some(1))]);
        assert_eq!(q("yi"), [("yi".into(), None)]);
        assert_eq!(q("ni3hao3"), [("ni".into(), Some(3)), ("hao".into(), Some(3))]);
        assert_eq!(q("ni hao"), [("ni".into(), None), ("hao".into(), None)]);
        assert_eq!(q("nǐhǎo"), [("ni".into(), Some(3)), ("hao".into(), Some(3))]);
        assert_eq!(q("lv4"), [("lv".into(), Some(4))]);
        assert_eq!(q("lü"), [("lv".into(), None)]);
        assert_eq!(q("xian"), [("xian".into(), None)]);
        assert_eq!(q("xi'an"), [("xi".into(), None), ("an".into(), None)]);
        assert_eq!(q("yi1qi3"), [("yi".into(), Some(1)), ("qi".into(), Some(3))]);
        assert_eq!(q("ma0"), [("ma".into(), Some(5))]);
        assert!(parse_query("book").is_none());
        assert!(parse_query("zzzz").is_none());
        assert!(parse_query("he").is_some());
    }

    #[test]
    fn matching() {
        let yi1 = parse_query("yi1").unwrap();
        assert_eq!(match_query("yi1", &yi1), Some(PinyinMatch::Exact));
        assert_eq!(match_query("yi1 qi3", &yi1), Some(PinyinMatch::Prefix));
        assert_eq!(match_query("yi4", &yi1), None);
        assert_eq!(
            match_query("yi1 qi3", &parse_query("yi1qi3").unwrap()),
            Some(PinyinMatch::Exact)
        );
    }

    #[test]
    fn answers() {
        assert!(answer_matches("yin2hang2", "yin2 hang2"));
        assert!(answer_matches("yin2 hang2", "yin2 hang2"));
        assert!(answer_matches("yínháng", "yin2 hang2"));
        assert!(!answer_matches("yin2xing2", "yin2 hang2"));
        assert!(!answer_matches("yin2hang", "yin2 hang2"));
        assert!(answer_matches("lv4", "lu:4"));
        assert!(answer_matches("lü4", "lu:4"));
        assert!(answer_matches("xiu1xi", "xiu1 xi5"));
        assert!(answer_matches("xiu1xi5", "xiu1 xi5"));
        assert!(answer_matches("xiu1xi0", "xiu1 xi5"));
        assert!(!answer_matches("xiu1xi1", "xiu1 xi5"));
        assert!(answer_matches("lue4", "lve4"));
        assert!(!answer_matches("ai", "ai4"));
    }

    #[test]
    fn marks_to_numbers() {
        assert_eq!(numbered_from_marks("yìqǐ").unwrap(), "yi4 qi3");
        assert_eq!(numbered_from_marks("bàba").unwrap(), "ba4 ba5");
    }
}
