//! Where the app keeps its files, following the XDG base directory spec.

use std::env;
use std::path::{Path, PathBuf};

/// The folder name under the XDG base folders.
const NAME: &str = "xuexi";

/// `$XDG_DATA_HOME/xuexi`, or `~/.local/share/xuexi`.
pub fn data_dir() -> PathBuf {
    xdg_dir("XDG_DATA_HOME", ".local/share")
}

/// `$XDG_CACHE_HOME/xuexi`, or `~/.cache/xuexi`. Holds downloads.
pub fn cache_dir() -> PathBuf {
    xdg_dir("XDG_CACHE_HOME", ".cache")
}

pub fn dictionary_db() -> PathBuf {
    data_dir().join("dictionary.db")
}

pub fn user_db() -> PathBuf {
    data_dir().join("user.db")
}

fn xdg_dir(var: &str, fallback: &str) -> PathBuf {
    xdg_base(var, fallback).join(NAME)
}

fn xdg_base(var: &str, fallback: &str) -> PathBuf {
    // The spec says a relative path in these variables is invalid and must be ignored.
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

pub fn home() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Shows a path with the home folder written as `~`.
pub fn tilde(path: &Path) -> String {
    let home = home();
    match path.strip_prefix(&home) {
        Ok(rest) if home != Path::new("/") => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// Expands a leading `~` typed by the user (or quoted, so the shell left it), and makes the
/// path absolute, so messages show where a file really goes. Relative paths are taken from the
/// current folder, as the shell does; nothing on disk is read.
pub fn expand(path: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) if rest.as_os_str().is_empty() => home(),
        Ok(rest) => home().join(rest),
        Err(_) => std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_gives_an_absolute_path() {
        assert_eq!(expand(Path::new("~")), home());
        assert_eq!(expand(Path::new("~/a/b")), home().join("a/b"));
        assert_eq!(expand(Path::new("/a/b")), PathBuf::from("/a/b"));
        assert_eq!(expand(Path::new("a/b")), env::current_dir().unwrap().join("a/b"));
        // Only a `~` of its own is the home folder; `~user` and `tk~/` are plain names.
        assert!(expand(Path::new("tk~/a")).ends_with("tk~/a"));
        assert!(expand(Path::new("~user/a")).is_absolute());
    }
}
