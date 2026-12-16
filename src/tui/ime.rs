//! An input method left in Chinese mode would swallow the single-letter
//! shortcuts. Outside text boxes the app switches fcitx5 or ibus off, then
//! restores what was active. Any other input method keeps its own toggle.

use std::process::{Command, Stdio};

enum Kind {
    Fcitx5,
    /// The engine to restore.
    Ibus(String),
}

#[derive(Default)]
pub struct Ime {
    /// What the app switched off, to restore later.
    switched_off: Option<Kind>,
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The first keyboard-layout engine ibus has, used as "off".
fn ibus_keyboard_engine() -> String {
    run("gsettings", &["get", "org.freedesktop.ibus.general", "preload-engines"])
        .and_then(|list| {
            list.split(['\'', '"'])
                .find(|e| e.starts_with("xkb:"))
                .map(str::to_string)
        })
        .unwrap_or_else(|| "xkb:us::eng".to_string())
}

impl Ime {
    /// Called when focus leaves a text box.
    pub fn off(&mut self) {
        if self.switched_off.is_some() {
            return;
        }
        // fcitx5-remote prints 2 when the input method is active.
        if run("fcitx5-remote", &[]).as_deref() == Some("2") {
            if run("fcitx5-remote", &["-c"]).is_some() {
                self.switched_off = Some(Kind::Fcitx5);
            }
            return;
        }
        if let Some(engine) = run("ibus", &["engine"]).filter(|e| !e.is_empty() && !e.starts_with("xkb:")) {
            let keyboard = ibus_keyboard_engine();
            if run("ibus", &["engine", &keyboard]).is_some() {
                self.switched_off = Some(Kind::Ibus(engine));
            }
        }
    }

    /// Called when focus enters a text box, and on exit.
    pub fn restore(&mut self) {
        match self.switched_off.take() {
            Some(Kind::Fcitx5) => {
                run("fcitx5-remote", &["-o"]);
            }
            Some(Kind::Ibus(engine)) => {
                run("ibus", &["engine", &engine]);
            }
            None => {}
        }
    }
}

impl Drop for Ime {
    fn drop(&mut self) {
        self.restore();
    }
}
