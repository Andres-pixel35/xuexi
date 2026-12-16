//! Colour roles and the three themes. `Dark` and `Light` paint their own background, so the
//! app reads the same on any terminal, transparent ones included. `Terminal` keeps the
//! terminal's own background and palette; its faint text is the terminal's text colour, dimmed,
//! never "bright black", which some palettes make invisible. Every state also has a word or symbol.

use std::sync::atomic::{AtomicU8, Ordering};

use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
    Terminal,
}

pub const SETTING: &str = "theme";

impl Theme {
    pub fn name(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
            Theme::Terminal => "terminal",
        }
    }

    pub fn parse(s: &str) -> Option<Theme> {
        [Theme::Dark, Theme::Light, Theme::Terminal]
            .into_iter()
            .find(|t| t.name() == s)
    }

    pub fn next(self) -> Theme {
        match self {
            Theme::Dark => Theme::Light,
            Theme::Light => Theme::Terminal,
            Theme::Terminal => Theme::Dark,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(theme: Theme) {
    CURRENT.store(theme as u8, Ordering::Relaxed);
}

pub fn current() -> Theme {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Theme::Light,
        2 => Theme::Terminal,
        _ => Theme::Dark,
    }
}

/// Colours from the 256-colour palette's fixed part (16 to 255), which terminals do not
/// re-theme, so they look the same everywhere.
struct Palette {
    bg: u8,
    fg: u8,
    dim: u8,
    rule: u8,
    accent: u8,
    ok: u8,
    err: u8,
    /// The last stroke of the 学西汉语 mark, near the brand's vermilion.
    mark: u8,
}

const DARK: Palette = Palette {
    bg: 234,
    fg: 252,
    dim: 246,
    rule: 240,
    accent: 179,
    ok: 114,
    err: 174,
    mark: 167,
};

const LIGHT: Palette = Palette {
    bg: 255,
    fg: 235,
    dim: 242,
    rule: 248,
    accent: 130,
    ok: 28,
    err: 124,
    mark: 124,
};

fn palette() -> Option<&'static Palette> {
    match current() {
        Theme::Dark => Some(&DARK),
        Theme::Light => Some(&LIGHT),
        Theme::Terminal => None,
    }
}

fn color(pick: fn(&Palette) -> u8, fallback: Color) -> Style {
    match palette() {
        Some(p) => Style::new().fg(Color::Indexed(pick(p))),
        None => Style::new().fg(fallback),
    }
}

/// What every cell starts as: the theme's background and text colour.
pub fn base() -> Style {
    match palette() {
        Some(p) => Style::new().fg(Color::Indexed(p.fg)).bg(Color::Indexed(p.bg)),
        None => Style::new(),
    }
}

pub fn fg() -> Style {
    match palette() {
        Some(p) => Style::new().fg(Color::Indexed(p.fg)),
        None => Style::new(),
    }
}
pub fn bold() -> Style {
    fg().add_modifier(Modifier::BOLD)
}
pub fn dim() -> Style {
    match palette() {
        Some(p) => Style::new().fg(Color::Indexed(p.dim)),
        None => Style::new().add_modifier(Modifier::DIM),
    }
}
pub fn accent() -> Style {
    color(|p| p.accent, Color::Yellow)
}
pub fn accent_bold() -> Style {
    accent().add_modifier(Modifier::BOLD)
}
pub fn ok() -> Style {
    color(|p| p.ok, Color::Green)
}
pub fn err() -> Style {
    color(|p| p.err, Color::Red)
}
pub fn mark() -> Style {
    color(|p| p.mark, Color::Red)
}
pub fn selected() -> Style {
    fg().add_modifier(Modifier::REVERSED)
}
pub fn rule() -> Style {
    match palette() {
        Some(p) => Style::new().fg(Color::Indexed(p.rule)),
        None => Style::new().add_modifier(Modifier::DIM),
    }
}
