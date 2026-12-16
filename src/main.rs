/// `println!` for the commands' output: on an error, such as a closed pipe (`xuexi list | head`),
/// it returns from the function instead of panicking, and `main` ends quietly.
macro_rules! say {
    () => {
        std::io::Write::write_all(&mut std::io::stdout(), b"\n")?
    };
    ($($arg:tt)*) => {
        std::io::Write::write_fmt(&mut std::io::stdout(), format_args!("{}\n", format_args!($($arg)*)))?
    };
}

mod brand;
mod cli;
mod dict;
mod entry;
mod error;
mod exchange;
mod paths;
mod pinyin;
mod progress;
mod search;
mod setup;
mod strokes;
#[cfg(test)]
mod testutil;
mod text;
mod time;
mod tui;

use std::process::ExitCode;

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::dict::Dict;
use crate::entry::Filter;
use crate::error::{Result, err};
use crate::progress::Status;

/// Offline Chinese study tool: a full-screen terminal app plus one-shot commands.
#[derive(Parser)]
#[command(
    name = "xuexi",
    version,
    about,
    after_help = "With no command, xuexi opens the full-screen app."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Downloads data and builds the dictionary (needs a network connection once)
    Setup {
        /// Download the latest data and rebuild, even if the dictionary is already set up
        #[arg(long)]
        update: bool,
        /// Keep the downloaded files (about 95 MB) so a later rebuild needs no network
        #[arg(long)]
        keep_downloads: bool,
    },
    /// Searches Chinese, pinyin (yi1, ni hao) or English
    Search(SearchCmd),
    /// Animates the stroke order of Chinese text, character by character
    Strokes {
        /// Chinese characters; any text works, with its spaces and punctuation kept in place
        hanzi: String,
        #[arg(long, value_enum, default_value_t = strokes::Speed::Normal)]
        speed: strokes::Speed,
    },
    /// Prints one entry: every reading of a character or word
    Show {
        /// A character or word, simplified or traditional
        hanzi: String,
    },
    /// Prints the list sorted by pinyin, filtered
    List {
        /// HSK levels to show, such as 1,3,5 or 7-9
        #[arg(long, value_name = "LEVELS")]
        hsk: Option<String>,
        /// Statuses to show: learning, known, new (comma-separated)
        #[arg(long, value_name = "STATUSES")]
        status: Option<String>,
        /// Only characters or only words
        #[arg(long = "type", value_enum, value_name = "TYPE")]
        kind: Option<Kind>,
    },
    /// Sets the status of a character or word
    Mark {
        hanzi: String,
        #[arg(value_enum)]
        status: StatusArg,
        /// Which reading, when there are several (hang2 or háng)
        #[arg(long, value_name = "PINYIN")]
        pinyin: Option<String>,
    },
    /// Counts by HSK level
    Stats,
    /// Exports progress and review history
    Export {
        #[arg(long, value_enum)]
        format: FormatArg,
        /// A folder for CSV (two files), a file for JSON
        #[arg(short = 'o', long = "output", value_name = "PATH")]
        output: PathBuf,
    },
    /// Imports progress and review history (merges; shows what changes)
    Import {
        /// A JSON export, progress.csv, reviews.csv, or a folder with both
        path: PathBuf,
        /// Show what would change without changing anything
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    Char,
    Word,
}

#[derive(Clone, Copy, ValueEnum)]
enum StatusArg {
    Learning,
    Known,
    New,
}

#[derive(Clone, Copy, ValueEnum)]
enum FormatArg {
    Csv,
    Json,
}

#[derive(Args)]
struct SearchCmd {
    /// What to look for
    #[arg(required = true, num_args = 1..)]
    text: Vec<String>,
    /// HSK levels to show, such as 1,3,5 or 7-9
    #[arg(long, value_name = "LEVELS")]
    hsk: Option<String>,
    /// How many results to print per group
    #[arg(long, value_name = "N", conflicts_with = "all")]
    #[arg(value_parser = clap::value_parser!(u32).range(1..))]
    limit: Option<u32>,
    /// Print every result
    #[arg(long)]
    all: bool,
    /// Print JSON, for scripts
    #[arg(long)]
    json: bool,
}

fn levels(arg: Option<&str>) -> Result<Filter> {
    let mut filter = Filter::default();
    if let Some(text) = arg {
        filter.levels = Filter::parse_levels(text).ok_or_else(|| {
            err(format!(
                "--hsk takes levels 1 to 6 and 7-9, such as 1,3,5; got “{text}”"
            ))
        })?;
    }
    Ok(filter)
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Some(Cmd::Setup { update, keep_downloads }) => setup::run(update, keep_downloads),
        Some(Cmd::Search(s)) => {
            let dict = Dict::open_default()?;
            let args = cli::SearchArgs {
                text: s.text.join(" "),
                filter: levels(s.hsk.as_deref())?,
                limit: if s.all {
                    None
                } else {
                    Some(s.limit.map_or(cli::DEFAULT_LIMIT, |n| n as usize))
                },
                json: s.json,
            };
            cli::search(&dict, &args)
        }
        Some(Cmd::Strokes { hanzi, speed }) => cli::strokes(&Dict::open_default()?, &hanzi, speed),
        Some(Cmd::Show { hanzi }) => {
            let dict = Dict::open_default()?;
            let status = |e: &entry::Entry| progress::status_of(&dict, e).map_or("new", |s| s.as_str()).to_string();
            cli::show(&dict, &hanzi, &status)
        }
        Some(Cmd::List { hsk, status, kind }) => {
            let dict = Dict::open_default()?;
            let mut filter = levels(hsk.as_deref())?;
            match kind {
                Some(Kind::Char) => filter.words = false,
                Some(Kind::Word) => filter.chars = false,
                None => {}
            }
            let mut statuses = Vec::new();
            for s in status
                .iter()
                .flat_map(|s| s.split(','))
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                statuses.push(
                    Status::parse(s).ok_or_else(|| err(format!("--status takes learning, known or new; got “{s}”")))?,
                );
            }
            // `new` is every entry not in the list, so it means the full list.
            if statuses.contains(&Status::New) {
                statuses.clear();
            }
            cli::list(&dict, &cli::ListArgs { filter, statuses })
        }
        Some(Cmd::Mark { hanzi, status, pinyin }) => {
            let dict = Dict::open_default()?;
            let status = match status {
                StatusArg::Learning => Status::Learning,
                StatusArg::Known => Status::Known,
                StatusArg::New => Status::New,
            };
            cli::mark(&dict, &hanzi, pinyin.as_deref(), status)
        }
        Some(Cmd::Stats) => cli::stats(&Dict::open_default()?),
        Some(Cmd::Export { format, output }) => {
            let format = match format {
                FormatArg::Csv => exchange::Format::Csv,
                FormatArg::Json => exchange::Format::Json,
            };
            cli::export(&Dict::open_default()?, format, &paths::expand(&output))
        }
        Some(Cmd::Import { path, dry_run }) => cli::import(&Dict::open_default()?, &paths::expand(&path), dry_run),
        None => {
            use std::io::IsTerminal;
            if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
                return Err(err(
                    "The full-screen app needs a terminal. See xuexi --help for the commands.",
                ));
            }
            let health = dict::check(&paths::dictionary_db());
            if !matches!(health, dict::Health::Ready(_)) {
                if !setup::offer(&health)? {
                    return Ok(());
                }
                setup::run(false, false)?;
            }
            tui::run(Dict::open_default()?)
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.is_silent() => ExitCode::SUCCESS,
        Err(e) => {
            let e = if e.is_damaged() {
                dict::diagnose().unwrap_or_else(|| e.to_string())
            } else {
                e.to_string()
            };
            eprintln!("xuexi: {e}");
            ExitCode::FAILURE
        }
    }
}
