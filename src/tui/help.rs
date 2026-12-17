//! The Keys screen (`?`).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::theme;
use super::widgets::{pieces, text};
use crate::brand;

const KEYS: [(&str, &str); 14] = [
    ("/", "type in the search box"),
    ("Esc", "leave a text box for the keys below, or go back"),
    ("1 2 3 4 5", "Search, My list, Review, Progress, Data"),
    (
        "Up Down  j k",
        "move in a list (k means known on an entry and in My list)",
    ),
    ("gg  G", "top, bottom"),
    ("Ctrl-D  Ctrl-U", "half a page down, up"),
    ("Enter  y", "open (starts a review too); copy to the clipboard"),
    ("l  k  n", "mark learning, known, new (on an open entry or in My list)"),
    ("a", "play stroke order"),
    ("m  w  e", "meanings, words, example sentences"),
    ("p", "hide or show pinyin under example sentences"),
    ("h", "show or hide the entries outside HSK"),
    ("f  Ctrl-F", "filter (use Ctrl-F inside a text box)"),
    ("q  Ctrl-C", "quit (q outside a text box, Ctrl-C from anywhere)"),
];

pub fn draw(buf: &mut Buffer, area: Rect) {
    text(buf, area, 3, 2, "Keys", theme::bold());
    for (i, (key, what)) in KEYS.iter().enumerate() {
        let y = 4 + i as u16;
        text(buf, area, 5, y, key, theme::accent());
        text(buf, area, 21, y, what, theme::fg());
    }
    let y = 5 + KEYS.len() as u16;
    text(
        buf,
        area,
        3,
        y,
        "Type or paste 汉字 from anywhere; any input method works. fcitx5 and",
        theme::dim(),
    );
    text(
        buf,
        area,
        3,
        y + 1,
        "ibus are switched off outside text boxes so letter keys reach the app.",
        theme::dim(),
    );
    let theme_now = theme::current();
    let x = text(buf, area, 3, y + 2, "Theme ", theme::fg());
    let x = text(buf, area, x, y + 2, theme_now.name(), theme::accent_bold());
    let hint = match theme_now {
        theme::Theme::Dark | theme::Theme::Light => "   own background; t changes it",
        theme::Theme::Terminal => "   your terminal's colours; t changes it",
    };
    text(buf, area, x, y + 2, hint, theme::dim());
    draw_mark(buf, area, y + 4);
}

/// The 学西汉语 mark with the name under it: right of the keys when the window is wide enough,
/// else under them (from row `below`) when it is tall enough, else not at all.
fn draw_mark(buf: &mut Buffer, area: Rect, below: u16) {
    // The keys take the 80 columns; the mark's block is the mark, a blank row and the name.
    let (w, h) = (brand::MARK_WIDTH, brand::MARK_HEIGHT + 2);
    let (x, y) = if area.width >= 80 + w + 4 {
        (area.right() - w - 3, 4)
    } else if area.bottom().saturating_sub(2) > below + h {
        (5, below)
    } else {
        return;
    };
    for row in 0..brand::MARK.len() {
        let parts: Vec<_> = brand::mark_row(row)
            .into_iter()
            .map(|(s, red)| (s, if red { theme::mark() } else { theme::fg() }))
            .collect();
        pieces(buf, area, x, y + row as u16, &parts);
    }
    // The name is 8 columns wide, centred under the 16 of the mark.
    text(buf, area, x + 4, y + h - 1, brand::NAME, theme::bold());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the mark is on the Keys screen at this size; it must never be cut off.
    fn shows_mark(w: u16, h: u16) -> bool {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        draw(&mut buf, area);
        let screen: String = buf.content.iter().map(|c| c.symbol()).collect();
        // A wide character's second cell holds a space.
        let shown = screen.replace(' ', "").contains(brand::NAME);
        assert_eq!(
            shown,
            screen.contains("▀▀▀▀▀▀██▀██▀▀▀▀▀"),
            "{w}×{h}: mark and name go together"
        );
        shown
    }

    #[test]
    fn mark_only_where_it_fits() {
        assert!(!shows_mark(80, 24));
        assert!(!shows_mark(99, 35));
        assert!(shows_mark(100, 24));
        assert!(shows_mark(80, 36));
    }
}
