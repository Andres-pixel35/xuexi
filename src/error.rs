//! One error type for the whole app: a message meant for the user.

use std::fmt;

#[derive(Debug)]
pub struct Error(pub String);

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Builds an `Error` from anything printable.
pub fn err(msg: impl fmt::Display) -> Error {
    Error(msg.to_string())
}

macro_rules! from_error {
    ($($t:ty),*) => {$(
        impl From<$t> for Error {
            fn from(e: $t) -> Self {
                Error(e.to_string())
            }
        }
    )*};
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        // The reader went away (`xuexi list | head`): nothing to report.
        if e.kind() == std::io::ErrorKind::BrokenPipe {
            Error(String::new())
        } else {
            Error(e.to_string())
        }
    }
}

impl Error {
    /// True when output stopped because the reader closed the pipe.
    pub fn is_silent(&self) -> bool {
        self.0.is_empty()
    }

    /// True when a database turned out to be damaged while the app was using it.
    pub fn is_damaged(&self) -> bool {
        self.0.starts_with(DAMAGED)
    }
}

/// Starts the message of an error that a damaged database caused; `main` then finds which file it is.
pub const DAMAGED: &str = "A data file is damaged";

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::*;
        Error(match e.sqlite_error_code() {
            Some(DatabaseCorrupt | NotADatabase) => format!("{DAMAGED} ({e})."),
            Some(DiskFull) => {
                "The disk is full, so the change could not be saved. Free some space and try again.".into()
            }
            Some(ReadOnly) => format!(
                "The change could not be saved: a file in {} is read-only.",
                crate::paths::tilde(&crate::paths::data_dir())
            ),
            Some(DatabaseBusy | DatabaseLocked) => {
                "Another xuexi is busy with your progress file. Try again in a moment.".into()
            }
            _ => e.to_string(),
        })
    }
}

/// "Permission denied (os error 13)" → "Permission denied".
pub fn without_os_code(text: &str) -> String {
    match text.rfind(" (os error ") {
        Some(i) if text.ends_with(')') => text[..i].to_string(),
        _ => text.to_string(),
    }
}

from_error!(csv::Error, serde_json::Error, zip::result::ZipError, fsrs::FSRSError);

/// Adds context in front of an error message.
pub trait Context<T> {
    fn context(self, what: impl fmt::Display) -> Result<T>;
}

impl<T, E: fmt::Display> Context<T> for std::result::Result<T, E> {
    fn context(self, what: impl fmt::Display) -> Result<T> {
        self.map_err(|e| Error(format!("{what}: {e}")))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn os_codes_are_dropped() {
        assert_eq!(
            super::without_os_code("Permission denied (os error 13)"),
            "Permission denied"
        );
        assert_eq!(super::without_os_code("No (such) thing"), "No (such) thing");
    }
}
