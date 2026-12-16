//! Drawing helpers on the 80×24 cell grid.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::theme;
use crate::entry::{Entry, level_name};
use crate::progress::Status;
use crate::text::{fit, pad, width};

/// Writes `s` at (x, y) inside `area`, clipped to its right edge. Returns
/// the column after the text.
pub fn text(buf: &mut Buffer, area: Rect, x: u16, y: u16, s: &str, style: Style) -> u16 {
    if y >= area.bottom() || x >= area.right() {
        return x;
    }
    let max = (area.right() - x) as usize;
    let (end, _) = buf.set_stringn(x, y, s, max, style);
    end
}

/// Writes pieces one after another.
pub fn pieces(buf: &mut Buffer, area: Rect, x: u16, y: u16, parts: &[(&str, Style)]) -> u16 {
    let mut x = x;
    for (s, style) in parts {
        x = text(buf, area, x, y, s, *style);
    }
    x
}

/// Writes `s` so that it ends at column `right`.
pub fn text_right(buf: &mut Buffer, area: Rect, right: u16, y: u16, s: &str, style: Style) {
    let w = width(s) as u16;
    text(buf, area, right.saturating_sub(w), y, s, style);
}

pub fn hrule(buf: &mut Buffer, area: Rect, y: u16) {
    for x in area.left()..area.right() {
        buf[(x, y)].set_symbol("─").set_style(theme::rule());
    }
}

pub fn vrule(buf: &mut Buffer, x: u16, top: u16, bottom: u16) {
    for y in top..bottom {
        buf[(x, y)].set_symbol("│").set_style(theme::rule());
    }
}

/// Fills a row from `x` to `right` with a style (for the selected row).
pub fn fill(buf: &mut Buffer, x: u16, right: u16, y: u16, style: Style) {
    buf.set_style(Rect::new(x, y, right.saturating_sub(x), 1), style);
}

pub const TABS: [&str; 5] = [" 1 Search ", " 2 My list ", " 3 Review ", " 4 Progress ", " 5 Data "];

/// The tab row, the rules under it and above the footer, and the footer keys.
pub fn chrome(buf: &mut Buffer, area: Rect, active: Option<usize>, keys: &[(&str, &str)]) {
    text(buf, area, 1, 0, crate::brand::NAME, theme::bold());
    let mut x = 14;
    for (i, t) in TABS.iter().enumerate() {
        let style = if Some(i) == active {
            theme::selected()
        } else {
            theme::dim()
        };
        text(buf, area, x, 0, t, style);
        x += width(t) as u16 + 1;
    }
    text_right(buf, area, area.right() - 2, 0, "? help", theme::dim());
    hrule(buf, area, 1);
    hrule(buf, area, area.bottom() - 2);
    footer(buf, area, keys);
}

pub fn footer(buf: &mut Buffer, area: Rect, keys: &[(&str, &str)]) {
    let y = area.bottom() - 1;
    let mut x = 1;
    for (key, what) in keys {
        x = text(buf, area, x, y, key, theme::accent_bold()) + 1;
        x = text(buf, area, x, y, what, theme::dim()) + 2;
    }
}

pub fn status_style(status: Status) -> Style {
    match status {
        Status::New => theme::fg(),
        Status::Learning => theme::accent_bold(),
        Status::Known => theme::ok().add_modifier(ratatui::style::Modifier::BOLD),
    }
}

/// `Learning`, `Known`, `New`.
pub fn status_word(status: Status) -> &'static str {
    match status {
        Status::New => "New",
        Status::Learning => "Learning",
        Status::Known => "Known",
    }
}

/// Column widths of an entry row.
pub struct Columns {
    pub hanzi: usize,
    pub pinyin: usize,
    pub meaning: usize,
}

/// One list row: hanzi, pinyin, meaning, then `tail` (status, level).
/// `selected` shows it in reverse video across `right`.
pub fn entry_row(
    buf: &mut Buffer,
    area: Rect,
    y: u16,
    e: &Entry,
    cols: &Columns,
    tail: &[(String, Style)],
    selected: bool,
) {
    let x0 = area.left() + 1;
    let base = if selected { theme::selected() } else { theme::fg() };
    if selected {
        fill(buf, x0, area.right(), y, theme::selected());
    }
    let mut x = text(
        buf,
        area,
        x0 + 1,
        y,
        &pad(&fit(&e.simp, cols.hanzi - 1), cols.hanzi),
        base,
    );
    x = text(
        buf,
        area,
        x,
        y,
        &pad(&fit(&e.display, cols.pinyin - 1), cols.pinyin),
        base,
    );
    x = text(
        buf,
        area,
        x,
        y,
        &pad(&fit(&e.gloss, cols.meaning.saturating_sub(1)), cols.meaning),
        base,
    );
    for (s, style) in tail {
        x = text(buf, area, x, y, s, if selected { theme::selected() } else { *style });
    }
}

/// The names of the columns above an entry list, in `row` (its top line), aligned as
/// `entry_row` places the cells. `tail` names the cells after the meaning, with their widths.
pub fn column_names(buf: &mut Buffer, row: Rect, cols: &Columns, tail: &[(&str, usize)]) {
    let style = theme::dim();
    let y = row.top();
    let mut x = row.left() + 2;
    for (name, w) in [
        ("Hanzi", cols.hanzi),
        ("Pinyin", cols.pinyin),
        ("Meaning", cols.meaning),
    ]
    .into_iter()
    .chain(tail.iter().copied())
    {
        text(buf, row, x, y, name, style);
        x += w as u16;
    }
}

impl Columns {
    /// Sizes the columns to the rows shown: hanzi and pinyin as wide as the
    /// widest (within limits), the meaning takes what is left of `row_width`
    /// after the row's one-cell margin and `tail` cells.
    pub fn fit<'a>(rows: impl Iterator<Item = &'a Entry>, row_width: usize, tail: usize) -> Columns {
        // At least as wide as the column names, "Hanzi" and "Pinyin", and a space.
        let (mut hz, mut py) = (4, 4);
        for e in rows {
            hz = hz.max(width(&e.simp));
            py = py.max(width(&e.display));
        }
        let mut hanzi = (hz + 2).min(10);
        let mut pinyin = (py + 3).min(13);
        // The meaning gets at least 16 cells; long words and readings are cut
        // with … rather than squeezing it.
        let room = row_width.saturating_sub(2 + tail);
        while hanzi + pinyin + 16 > room && (pinyin > 8 || hanzi > 6) {
            if pinyin > 8 {
                pinyin -= 1;
            } else {
                hanzi -= 1;
            }
        }
        let meaning = room.saturating_sub(hanzi + pinyin).max(4);
        Columns { hanzi, pinyin, meaning }
    }
}

/// The first visible row so that `sel` shows in `height` rows.
pub fn scroll_to(sel: usize, top: usize, height: usize) -> usize {
    if sel < top {
        sel
    } else if height > 0 && sel >= top + height {
        sel + 1 - height
    } else {
        top
    }
}

/// The HSK cell of a list row, under the column name `HSK`: `  1`, `7-9` or blank, and a space.
pub fn level_cell(e: &Entry) -> String {
    format!("{:>3} ", e.hsk.map(crate::entry::level_short).unwrap_or_default())
}

/// `HSK 1` or nothing.
pub fn level(e: &Entry) -> String {
    e.hsk.map(level_name).unwrap_or_default()
}

/// Row 2 of Search and My list: the box, and the filter on the right.
/// Returns where the terminal cursor goes while the box has focus, so an
/// input method opens its window there.
///
/// While the box has focus its hint sits on the rule above it, not inside it: the input method
/// draws the text being composed at the cursor, over whatever the app drew there, and the app
/// sees nothing until the text is committed, so a hint in the box would show through.
pub fn search_line(
    buf: &mut Buffer,
    area: Rect,
    input: &super::input::TextInput,
    editing: bool,
    filter: &str,
) -> Option<(u16, u16)> {
    let y = area.top() + 2;
    let label = format!("HSK: {filter}");
    let all = filter == "all levels";
    let fx = (area.right() - 18).min(area.right().saturating_sub(width(&label) as u16 + 2));
    text(
        buf,
        area,
        fx,
        y,
        &label,
        if all { theme::dim() } else { theme::accent_bold() },
    );
    let x = text(buf, area, 1, y, "Search  ", theme::dim());
    let room = fx.saturating_sub(x + 2) as usize;
    if input.is_empty() {
        if editing {
            let hint = format!(" {} ", fit("type 汉字, pinyin or English; Esc for other keys", room));
            text(buf, area, x - 1, y - 1, &hint, theme::dim());
            return Some((x, y));
        }
        text(buf, area, x, y, &fit("press / to type", room), theme::dim());
        return None;
    }
    let (before, after) = input.view(room);
    let cx = text(buf, area, x, y, &before, theme::bold());
    text(buf, area, cx, y, &after, theme::bold());
    editing.then_some((cx, y))
}

/// Word-wraps `s` to `w` cells. Chinese text may break between any two
/// characters; other text breaks at spaces.
pub fn wrap(s: &str, w: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in split_keep(s) {
        let fits = width(&line) + width(&word) <= w;
        if !fits && !line.is_empty() {
            lines.push(line.trim_end().to_string());
            line = String::new();
        }
        if line.is_empty() && word == " " {
            continue;
        }
        if width(&word) > w {
            // A single word longer than the line: cut it.
            for c in word.chars() {
                if width(&line) + unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) > w {
                    lines.push(std::mem::take(&mut line));
                }
                line.push(c);
            }
        } else {
            line.push_str(&word);
        }
    }
    if !line.trim().is_empty() {
        lines.push(line.trim_end().to_string());
    }
    lines
}

/// Splits into words, spaces and single wide characters.
fn split_keep(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        let wide = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) > 1;
        if c == ' ' || wide {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            out.push(c.to_string());
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// A line of styled pieces, for scrollable content.
pub type Styled = Vec<(String, Style)>;

pub fn draw_lines(buf: &mut Buffer, area: Rect, lines: &[Styled], scroll: usize) {
    for (i, line) in lines.iter().skip(scroll).take(area.height as usize).enumerate() {
        let parts: Vec<(&str, Style)> = line.iter().map(|(s, st)| (s.as_str(), *st)).collect();
        pieces(buf, area, area.left(), area.top() + i as u16, &parts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping() {
        assert_eq!(wrap("to love; to be fond of", 10), ["to love;", "to be fond", "of"]);
        assert_eq!(wrap("我喜欢学中文", 6), ["我喜欢", "学中文"]);
    }
}
