//! The 学西汉语 mark: 西 on a 16×16 pixel grid as half-block text, 16 columns × 8 rows. Its
//! last stroke, the bottom 横, is drawn in red: the stroke still being written.

/// The app's name as it is shown.
pub const NAME: &str = "学西汉语";

/// The mark's rows. Every character is one column wide (half blocks and spaces).
pub const MARK: [&str; 8] = [
    "▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄",
    "▀▀▀▀▀▀██▀██▀▀▀▀▀",
    " ▄▄▄▄▄██▄██▄▄▄▄ ",
    " ██▀▀▀██▀██▀▀██ ",
    " ██  ▄█▀ ██  ██ ",
    " ██▄█▀   ███ ██ ",
    " ██▄▄▄▄▄▄▄▄▄▄██ ",
    " ▀▀▀▀▀▀▀▀▀▀▀▀▀▀ ",
];

pub const MARK_WIDTH: u16 = 16;
pub const MARK_HEIGHT: u16 = MARK.len() as u16;

/// The rows and columns of `MARK` that belong to the last stroke.
const RED_ROWS: std::ops::Range<usize> = 6..8;
const RED_COLS: std::ops::Range<usize> = 3..13;

/// A row of the mark cut into its plain and red parts, in order.
pub fn mark_row(row: usize) -> Vec<(&'static str, bool)> {
    let line = MARK[row];
    if !RED_ROWS.contains(&row) {
        return vec![(line, false)];
    }
    let at = |col: usize| line.char_indices().nth(col).map_or(line.len(), |(i, _)| i);
    let (a, b) = (at(RED_COLS.start), at(RED_COLS.end));
    vec![(&line[..a], false), (&line[a..b], true), (&line[b..], false)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::width;

    #[test]
    fn mark_is_a_16_by_8_block() {
        for (i, line) in MARK.iter().enumerate() {
            assert_eq!(width(line), MARK_WIDTH as usize, "row {i}");
            assert!(line.chars().all(|c| " ▀▄█".contains(c)), "row {i}");
            let parts = mark_row(i);
            assert_eq!(parts.iter().map(|(s, _)| *s).collect::<String>(), *line);
        }
        assert_eq!(mark_row(6)[1], ("▄▄▄▄▄▄▄▄▄▄", true));
        assert_eq!(mark_row(7)[1], ("▀▀▀▀▀▀▀▀▀▀", true));
    }
}
