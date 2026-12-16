//! The Data tab: export, and import with a preview first.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::input::TextInput;
use super::theme;
use super::widgets::{pieces, text};
use crate::dict::Dict;
use crate::exchange::{self, Format, Preview};
use crate::paths;
use crate::setup::thousands;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Format,
    ExportPath,
    Export,
    ImportPath,
    Import,
    Cancel,
}

pub struct DataTab {
    format: Format,
    export_path: TextInput,
    import_path: TextInput,
    field: Field,
    preview: Option<Preview>,
    /// Said beside the preview when the import is unusually large.
    size_warning: Option<String>,
    /// The result of the last export: text and whether it failed.
    export_msg: Option<(String, bool)>,
    import_msg: Option<(String, bool)>,
}

const JSON_NAME: &str = "xuexi.json";

const NOT_FULL: &str = "Type a full path, starting with ~/ or /.";

/// A path typed in a box here, if it starts at `/` or the home folder. A relative path would
/// land in whatever folder xuexi was started from, which the app shows nowhere: stray keys once
/// turned `~/xuexi/xuexi.json` into `tk~/xuexi/xuexi.json` and an export went into a git checkout.
fn typed_path(raw: &str) -> Option<PathBuf> {
    let path = Path::new(raw);
    (path.is_absolute() || path.starts_with("~")).then(|| paths::expand(path))
}

/// `~/Documents/xuexi/` where a Documents folder exists, else `~/xuexi/`.
fn default_folder() -> String {
    let docs = paths::home().join("Documents");
    let base = if docs.is_dir() { docs } else { paths::home() };
    format!("{}/", paths::tilde(&base.join("xuexi")))
}

impl DataTab {
    pub fn new() -> DataTab {
        let mut export_path = TextInput::default();
        export_path.set(&default_folder());
        DataTab {
            format: Format::Csv,
            export_path,
            import_path: TextInput::default(),
            field: Field::Format,
            preview: None,
            size_warning: None,
            export_msg: None,
            import_msg: None,
        }
    }

    /// True while a path box has focus.
    pub fn typing(&self) -> bool {
        matches!(self.field, Field::ExportPath | Field::ImportPath)
    }

    pub fn paste(&mut self, s: &str) {
        match self.field {
            Field::ExportPath => self.export_path.insert_str(s.trim()),
            Field::ImportPath => self.import_path.insert_str(s.trim()),
            _ => {}
        }
    }

    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        let mut keys = vec![("Tab", "next field")];
        if self.field == Field::Format {
            keys.push(("Space", "choose"));
        }
        keys.push(("Enter", "run"));
        if self.preview.is_some() {
            keys.push(("Esc", "cancel"));
        } else if self.typing() {
            keys.push(("Esc", "leave the box"));
        }
        keys
    }

    fn fields(&self) -> Vec<Field> {
        let mut f = vec![Field::Format, Field::ExportPath, Field::Export, Field::ImportPath];
        if self.preview.is_some() {
            f.extend([Field::Import, Field::Cancel]);
        }
        f
    }

    fn move_by(&mut self, d: isize) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.field).unwrap_or(0) as isize;
        let n = fields.len() as isize;
        self.field = fields[((at + d) % n + n) as usize % n as usize];
    }

    pub fn key(&mut self, dict: &Dict, key: KeyEvent) {
        match key.code {
            KeyCode::Tab | KeyCode::Down => return self.move_by(1),
            KeyCode::BackTab | KeyCode::Up => return self.move_by(-1),
            KeyCode::Esc => {
                if self.preview.take().is_some() {
                    self.field = Field::ImportPath;
                } else if self.typing() {
                    self.move_by(1);
                }
                return;
            }
            KeyCode::Enter => return self.run(dict),
            _ => {}
        }
        match self.field {
            Field::Format if matches!(key.code, KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right) => {
                self.toggle_format()
            }
            Field::ExportPath => {
                self.export_path.handle(key);
            }
            Field::ImportPath if self.import_path.handle(key) => self.preview = None,
            _ => {}
        }
    }

    /// CSV writes into a folder; JSON is one file in it.
    fn toggle_format(&mut self) {
        let path = self.export_path.text();
        match self.format {
            Format::Csv => {
                self.format = Format::Json;
                let dir = if path.ends_with('/') { path } else { format!("{path}/") };
                self.export_path.set(&format!("{dir}{JSON_NAME}"));
            }
            Format::Json => {
                self.format = Format::Csv;
                let dir = path.strip_suffix(JSON_NAME).map(str::to_string).unwrap_or(path);
                self.export_path.set(&dir);
            }
        }
    }

    fn run(&mut self, dict: &Dict) {
        match self.field {
            Field::Format => self.toggle_format(),
            Field::ExportPath | Field::Export => self.export(dict),
            Field::ImportPath => {
                self.import_msg = None;
                let raw = self.import_path.text();
                if raw.trim().is_empty() {
                    self.import_msg = Some(("Type the path of an export first.".into(), true));
                    return;
                }
                let Some(path) = typed_path(raw.trim()) else {
                    self.import_msg = Some((NOT_FULL.into(), true));
                    return;
                };
                if !path.exists() {
                    self.import_msg = Some((format!("There is no file or folder at {}.", paths::tilde(&path)), true));
                    return;
                }
                self.size_warning = exchange::size_warning(&path);
                match exchange::preview(dict, &path) {
                    Ok(p) => {
                        self.preview = Some(p);
                        self.field = Field::Import;
                    }
                    Err(e) => self.import_msg = Some((plain(&e), true)),
                }
            }
            Field::Import => {
                if let Some(p) = self.preview.take() {
                    self.import_msg = Some(match exchange::apply(dict, &p) {
                        Ok(()) => (format!("Imported: {}.", summary(&p)), false),
                        Err(e) => (format!("Nothing was imported: {}", plain(&e)), true),
                    });
                }
                self.field = Field::ImportPath;
            }
            Field::Cancel => {
                self.preview = None;
                self.field = Field::ImportPath;
            }
        }
    }

    fn export(&mut self, dict: &Dict) {
        let raw = self.export_path.text();
        if raw.trim().is_empty() {
            // An empty path would mean the folder xuexi was started from.
            let what = if self.format == Format::Csv { "folder" } else { "file" };
            self.export_msg = Some((format!("Type a {what} to export to first."), true));
            return;
        }
        let Some(path) = typed_path(raw.trim()) else {
            self.export_msg = Some((NOT_FULL.into(), true));
            return;
        };
        self.export_msg = Some(match exchange::export(dict, self.format, &path) {
            Ok(out) => {
                let entries = if out.items == 1 {
                    "1 entry".into()
                } else {
                    format!("{} entries", thousands(out.items))
                };
                let reviews = if out.reviews == 1 {
                    "1 review".into()
                } else {
                    format!("{} reviews", thousands(out.reviews))
                };
                (
                    format!("Wrote {entries} and {reviews} to {}", paths::tilde(&path)),
                    false,
                )
            }
            Err(e) => (
                format!("Could not export to {}: {}", paths::tilde(&path), plain(&e)),
                true,
            ),
        });
    }

    /// Draws rows 2 to 21. Returns the cursor position while typing.
    pub fn draw(&self, buf: &mut Buffer, area: Rect) -> Option<(u16, u16)> {
        let mut cursor = None;
        let focus = |f: Field| self.field == f;
        text(
            buf,
            area,
            1,
            3,
            "Export your progress and review history",
            theme::bold(),
        );
        let radio = |on: bool, name: &str| format!("({}) {name}", if on { "x" } else { " " });
        let csv = self.format == Format::Csv;
        let label_style = |f: Field| if focus(f) { theme::accent() } else { theme::dim() };
        text(buf, area, 3, 5, "Format   ", label_style(Field::Format));
        let style = |on: bool| if on { theme::accent() } else { theme::fg() };
        let mut x = text(buf, area, 12, 5, &radio(csv, "CSV"), style(csv));
        x = text(buf, area, x, 5, "   ", theme::fg());
        text(buf, area, x, 5, &radio(!csv, "JSON"), style(!csv));
        if focus(Field::Format) {
            let at = if csv { 13 } else { x + 1 };
            text(buf, area, at, 5, "x", theme::selected().patch(theme::accent()));
        }
        text(
            buf,
            area,
            3,
            6,
            if csv { "Folder   " } else { "File     " },
            label_style(Field::ExportPath),
        );
        if let Some(c) = path_box(buf, area, 6, &self.export_path, focus(Field::ExportPath)) {
            cursor = Some(c);
        }
        text(buf, area, 3, 7, "Writes   ", theme::dim());
        let writes = if csv {
            "progress.csv  reviews.csv".to_string()
        } else {
            JSON_NAME.to_string()
        };
        text(buf, area, 12, 7, &writes, theme::fg());
        button(buf, area, (12, 9), " Export ", focus(Field::Export));
        if let Some((msg, failed)) = &self.export_msg {
            text(buf, area, 22, 9, msg, if *failed { theme::err() } else { theme::ok() });
        }
        super::widgets::hrule(buf, area, 11);
        text(buf, area, 1, 12, "Import", theme::bold());
        text(buf, area, 3, 14, "File     ", label_style(Field::ImportPath));
        if self.import_path.is_empty() && !focus(Field::ImportPath) {
            text(
                buf,
                area,
                12,
                14,
                "a JSON export, progress.csv, reviews.csv or a folder",
                theme::dim(),
            );
        } else if let Some(c) = path_box(buf, area, 14, &self.import_path, focus(Field::ImportPath)) {
            cursor = Some(c);
        }
        if let Some(p) = &self.preview {
            draw_preview(buf, area, p, self.size_warning.as_deref());
            let label = format!(" Import {} ", short_summary(p));
            let x = button(buf, area, (3, 21), &label, focus(Field::Import));
            button(buf, area, (x + 3, 21), "Cancel", focus(Field::Cancel));
        } else if let Some((msg, failed)) = &self.import_msg {
            text(buf, area, 3, 16, msg, if *failed { theme::err() } else { theme::ok() });
        }
        cursor
    }
}

/// A path box; returns the cursor when it has focus.
fn path_box(buf: &mut Buffer, area: Rect, y: u16, input: &TextInput, focus: bool) -> Option<(u16, u16)> {
    let (before, after) = input.view(area.right().saturating_sub(14) as usize);
    let x = text(buf, area, 12, y, &before, theme::fg());
    text(buf, area, x, y, &after, theme::fg());
    focus.then_some((x, y))
}

/// Draws a button; returns the column after it.
fn button(buf: &mut Buffer, area: Rect, (x, y): (u16, u16), label: &str, focus: bool) -> u16 {
    let style: Style = if focus { theme::selected() } else { theme::fg() };
    text(buf, area, x, y, label, style)
}

/// An error without the `(os error 2)` that only helps programmers.
fn plain(e: &crate::error::Error) -> String {
    crate::error::without_os_code(&e.to_string())
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{} {many}", thousands(n))
    }
}

/// `42 reviews`, or the statuses when there are no reviews.
fn short_summary(p: &Preview) -> String {
    if p.reviews_to_add == 0 && p.statuses_to_update > 0 {
        plural(p.statuses_to_update, "status", "statuses")
    } else {
        plural(p.reviews_to_add, "review", "reviews")
    }
}

fn summary(p: &Preview) -> String {
    let mut s = format!("added {}", plural(p.reviews_to_add, "review", "reviews"));
    if p.statuses_to_update > 0 {
        s.push_str(&format!(
            ", updated {}",
            plural(p.statuses_to_update, "status", "statuses")
        ));
    }
    s
}

/// Rows 16 to 19 of the Data tab: the import preview.
fn draw_preview(buf: &mut Buffer, area: Rect, p: &Preview, warning: Option<&str>) {
    text(buf, area, 3, 16, "Preview. Nothing has changed yet.", theme::accent());
    let mut lines: Vec<Vec<(String, Style)>> = vec![vec![(
        format!("{} to add", plural(p.reviews_to_add, "review", "reviews")),
        theme::fg(),
    )]];
    if p.statuses_to_update > 0 {
        lines.push(vec![(
            format!("{} to update", plural(p.statuses_to_update, "status", "statuses")),
            theme::fg(),
        )]);
    }
    if p.reviews_present > 0 {
        lines.push(vec![(
            format!("{} already present, skipped", thousands(p.reviews_present)),
            theme::fg(),
        )]);
    }
    if let Some(first) = p.rejected.first() {
        let n = p.rejected.len();
        let what = if n == 1 {
            "1 row rejected".to_string()
        } else {
            format!("{} rows rejected", thousands(n))
        };
        let file = Path::new(&first.file)
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        lines.push(vec![
            (what, theme::err()),
            (format!("  {file} line {}: {}", first.line, first.reason), theme::fg()),
        ]);
    }
    if let Some(w) = warning {
        lines.insert(0, vec![(w.to_string(), theme::err())]);
    }
    for (i, line) in lines.iter().take(4).enumerate() {
        let parts: Vec<(&str, Style)> = line.iter().map(|(s, st)| (s.as_str(), *st)).collect();
        pieces(buf, area, 5, 17 + i as u16, &parts);
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn an_empty_export_path_is_refused() {
        let d = crate::testutil::dict();
        let mut tab = super::DataTab::new();
        tab.field = super::Field::ExportPath;
        tab.export_path.clear();
        tab.key(&d, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(
            tab.export_msg,
            Some(("Type a folder to export to first.".to_string(), true))
        );
    }

    #[test]
    fn a_relative_path_is_refused() {
        let d = crate::testutil::dict();
        let mut tab = super::DataTab::new();
        tab.field = super::Field::ExportPath;
        tab.export_path.set("tk~/xuexi/xuexi.json");
        tab.key(&d, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(tab.export_msg, Some((super::NOT_FULL.to_string(), true)));
        tab.field = super::Field::ImportPath;
        tab.import_path.set("xuexi.json");
        tab.key(&d, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(tab.import_msg, Some((super::NOT_FULL.to_string(), true)));
    }

    #[test]
    fn full_paths_are_taken() {
        let home = crate::paths::home();
        assert_eq!(super::typed_path("~/a.json"), Some(home.join("a.json")));
        assert_eq!(super::typed_path("~"), Some(home));
        assert_eq!(super::typed_path("/tmp/a.json"), Some("/tmp/a.json".into()));
        assert_eq!(super::typed_path("~user/a.json"), None);
    }
}
