//! Copying to the clipboard without a clipboard crate. A clipboard tool is used when the
//! desktop session has one (wl-copy on Wayland, xclip or xsel on X11), because it reports
//! whether it worked. Otherwise the terminal is asked to set the clipboard with OSC 52,
//! which also works over SSH but which some terminals ignore without saying so.

use std::io::Write;
use std::process::{Command, Stdio};

/// Each tool, its arguments, and the variable that says its display server is there.
const TOOLS: [(&str, &[&str], &str); 3] = [
    ("wl-copy", &[], "WAYLAND_DISPLAY"),
    ("xclip", &["-selection", "clipboard"], "DISPLAY"),
    ("xsel", &["--clipboard", "--input"], "DISPLAY"),
];

/// Copies `text` and says how, for the footer.
pub fn copy(text: &str) -> String {
    // Tests must not touch the clipboard of whoever runs them.
    if cfg!(test) {
        return format!("Copied {text} to the clipboard.");
    }
    for (cmd, args, display) in TOOLS {
        if std::env::var_os(display).is_some() && run(cmd, args, text) {
            return format!("Copied {text} to the clipboard.");
        }
    }
    let mut out = std::io::stdout();
    let sent = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes())).and_then(|_| out.flush());
    match sent {
        Ok(()) => format!("Sent {text} to the terminal's clipboard (OSC 52)."),
        Err(_) => "Could not copy: no clipboard tool, and the terminal could not be reached.".into(),
    }
}

/// Runs a clipboard tool with `text` as its input. The text never becomes an argument, and
/// the tool's output is discarded so that it cannot draw over the app.
fn run(cmd: &str, args: &[&str], text: &str) -> bool {
    let Ok(mut child) = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    // Dropping stdin closes it, so the tool sees the end of the text.
    let wrote = child
        .stdin
        .take()
        .is_some_and(|mut input| input.write_all(text.as_bytes()).is_ok());
    // These tools hand the clipboard to a background process and exit.
    child.wait().is_ok_and(|s| s.success()) && wrote
}

/// Standard base64 with padding, as OSC 52 expects.
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | ((*b as u32) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        // RFC 4648's test vectors, and Chinese text as UTF-8.
        let cases = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
            ("唱", "5ZSx"),
            ("爱好", "54ix5aW9"),
        ];
        for (text, encoded) in cases {
            assert_eq!(base64(text.as_bytes()), encoded, "{text}");
        }
    }
}
