//! Cleaning of text typed or pasted into a search box.

use unicode_normalization::UnicodeNormalization;

/// NFKC, then drops invisible characters and punctuation, collapses
/// whitespace and trims. NFKC turns full-width `ｙｉ１` into `yi1` and the
/// Kangxi radical `⼈` into `人`. Apostrophes and hyphens inside text are kept,
/// because `xi'an` and `e-mail` need them.
pub fn clean(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pending_space = false;
    for c in input.nfkc() {
        if c.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        // Apostrophes and hyphens are punctuation, but `clean` keeps them.
        if is_invisible(c) || (is_punctuation(c) && !matches!(c, '\'' | '’' | '-')) {
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(c);
    }
    // A kept apostrophe or hyphen at either end is noise.
    out.trim_matches(|c| matches!(c, '\'' | '’' | '-' | ' ')).to_string()
}

/// Characters that must never reach the terminal from stored or imported text: control
/// characters other than the newline (an escape character starts a terminal command), and the
/// bidirectional overrides and isolates (they can make text display in a misleading order).
pub fn is_unsafe(c: char) -> bool {
    (c.is_control() && c != '\n') || matches!(c as u32, 0x202A..=0x202E | 0x2066..=0x2069)
}

/// `s` without the characters `is_unsafe` names.
pub fn printable(s: &str) -> String {
    s.chars().filter(|c| !is_unsafe(*c)).collect()
}

/// Every character `is_unsafe` names, for SQL that removes them.
pub fn unsafe_chars() -> impl Iterator<Item = char> {
    (1u32..=0x9F)
        .chain(0x202A..=0x202E)
        .chain(0x2066..=0x2069)
        .filter_map(char::from_u32)
        .filter(|c| is_unsafe(*c))
}

pub fn is_invisible(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            0x00AD | 0x034F | 0x061C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F
            | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F
            | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFF8 | 0xE0000..=0xE0FFF)
}

/// Punctuation and symbols, ASCII and CJK: `,` `。` `？` `「` `…`.
pub fn is_punctuation(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(c as u32,
            0x00A1..=0x00BF | 0x00D7 | 0x00F7 | 0x2010..=0x2027 | 0x2030..=0x205E
            | 0x3000..=0x303F | 0x30FB | 0xFE10..=0xFE1F | 0xFE30..=0xFE6F | 0xFF01..=0xFF0F
            | 0xFF1A..=0xFF20 | 0xFF3B..=0xFF40 | 0xFF5B..=0xFF65)
}

/// True for a character from the CJK ideograph blocks.
pub fn is_han(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F | 0x30000..=0x323AF | 0x3007)
}

/// Display width in terminal cells (汉字 take two).
pub fn width(s: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(s)
}

/// Pads with spaces to `w` cells.
pub fn pad(s: &str, w: usize) -> String {
    let mut out = s.to_string();
    out.extend(std::iter::repeat_n(' ', w.saturating_sub(width(s))));
    out
}

/// Fits text into `w` cells. A list of meanings is cut after a whole
/// meaning (`to love; to be fond of` → `to love`); anything else ends in `…`.
pub fn fit(s: &str, w: usize) -> String {
    if width(s) <= w {
        return s.to_string();
    }
    let mut cut = None;
    for (i, _) in s.match_indices("; ") {
        if width(&s[..i]) <= w {
            cut = Some(i);
        }
    }
    if let Some(i) = cut {
        return s[..i].to_string();
    }
    let mut out = String::new();
    for c in s.chars() {
        if width(&out) + unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) + 1 > w {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_width_and_radicals() {
        assert_eq!(clean("ｙｉ１"), "yi1");
        assert_eq!(clean("⼈"), "人");
    }

    #[test]
    fn trims_punctuation_space_and_invisibles() {
        assert_eq!(clean("  我喜欢学中文。\n"), "我喜欢学中文");
        assert_eq!(clean("\u{200B}爱\u{FEFF}"), "爱");
        assert_eq!(clean("“he”"), "he");
        assert_eq!(clean("ni   hao"), "ni hao");
        assert_eq!(clean("xi'an"), "xi'an");
        assert_eq!(clean("'yi1'"), "yi1");
    }

    #[test]
    fn fitting() {
        assert_eq!(fit("to love; to be fond of", 18), "to love");
        assert_eq!(fit("gentle; mild; kind", 14), "gentle; mild");
        assert_eq!(fit("interjection of wonder", 10), "interject…");
        assert_eq!(pad("爱", 4), "爱  ");
    }
}
