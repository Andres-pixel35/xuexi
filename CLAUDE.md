# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

学西汉语 (`xuexi`): an offline Chinese study tool for Linux, in Rust (edition 2024, MSRV 1.95 because fsrs 7 needs `cfg_select!`). With no subcommand `xuexi` opens a full-screen ratatui app; subcommands (`setup`, `search`, `show`, `strokes`, …) are one-shot CLI output. `src/main.rs` is the clap dispatch.

## Commands

```sh
cargo build --release
cargo test                                  # unit tests only; they run on an in-memory fixture dictionary
cargo test pinyin::                         # one module; `cargo test <name> -- --nocapture` for one test
cargo test --locked -- --ignored timing     # the search benchmark; needs a real dictionary.db from `setup`
cargo clippy --all-targets -- -D warnings   # CI fails on any warning
cargo fmt                                   # max_width 120; CI runs `cargo fmt --check`
./target/release/xuexi setup                # downloads sources, builds dictionary.db (network, ~95 MB, once)
```

CI (`.github/workflows/ci.yml`) also runs tests in Arch, Ubuntu and Fedora containers, and does a clean Arch install through `packaging/arch/PKGBUILD` followed by a real `xuexi setup`. Keep `PKGBUILD` in its own folder: makepkg works in `./src` next to it, and `makepkg -C` deletes that.

## Architecture

**Two SQLite files, one connection.** `dict::Dict` opens `user.db` (progress, settings, reviews) as the main connection and attaches `dictionary.db` read-only as `dict`. Table names are unique across both, so queries never name a schema. `dictionary.db` is rebuilt wholesale by `setup`; `user.db` is never touched by setup and never deleted or overwritten if it can't be read. Changing the dictionary schema means bumping `SCHEMA_VERSION` in `src/dict.rs`, which `dict::check` uses to report missing, damaged, outdated or ready at start-up.

**Setup pipeline (`src/setup/`).** `sources.rs` pins every download (GitHub sources by commit) → `download.rs` caches with size limits (file names start with a hash of the URL, so a new pin refetches) → `build.rs` turns the files into `dictionary.db` → `mod.rs` draws the progress board and cleans up. Every text column passes through `strip_unsafe_text` so no source can inject terminal escape sequences. Tatoeba is not pinned, so if it can't be read the build continues with `has_sentences` = 0 instead of failing.

**Entries.** An entry is keyed by (simplified, reading); the reading identity form is CC-CEDICT's, lower-cased, `u:` as `v` (`ai4 ren5`). Lookups by hanzi order by entry id, and ids follow the default ranking (HSK level, word length, HSK's own reading, real meaning before "variant of…", then `pinyin::sort_key`). That is why 绿 gives lǜ first. Do not reorder ids casually; many outputs depend on it. Data sources: character meanings from hanzidict, word meanings from CC-CEDICT, HSK levels from ofou/hsk (level 7 means 7–9; HSK words match CC-CEDICT readings by letters, not tones, because HSK writes spoken tone changes).

**Filter.** `entry::Filter` holds the HSK levels, kinds, outside-HSK switch and statuses, saved as settings by `tui/filter.rs`. `Filter::sql_on` is the one SQL test for all of it; statuses live in `user.db`, so it finds the few recorded entries through `items` and treats every other entry as new. `Filter::allows` checks only levels and kinds (pinyin search adds `allows_status`). A row filtered by level is labelled with the level that matched (`Filter::relabel`): `entry::list` and `progress::my_list` apply it, results from `search::load` need it applied. My list keeps its own statuses and uses `Filter::any_status`.

**Clipboard (`tui/clipboard.rs`).** `y` copies with wl-copy, xclip or xsel when the session has a display for them, else with OSC 52; no clipboard crate.

**Progress.** `progress.rs` stores a status record plus review history per item; FSRS card state is always derived from them (`derive`), never stored on its own, so `exchange.rs` import/export (CSV folder or JSON) round-trips. Import previews first, runs in one transaction, sanitises text through `text::printable`, rejects rows for unknown entries or dated more than a day ahead, and takes a row's char/word kind from the dictionary, not the file.

**Search (`search.rs`, `pinyin.rs`).** One box for Chinese, pinyin and English; results are groups of entry ids. Pinyin ranks HSK entries first (exact reading, then prefix, by level and length); Chinese and English rank exact match, then HSK level, then shorter word. Typed/pasted text is cleaned by `text.rs` (NFKC, invisible chars, punctuation).

**Strokes (`strokes.rs`, `cli.rs`, `tui/player.rs`).** Make Me a Hanzi paths are rasterised to 64×48 pixels (32×16 sextant cells), each pixel placed along the stroke's median so strokes reveal along their centre line. The data has no punctuation, so `strokes::mark` draws common marks from shapes defined in that file. `xuexi strokes` redraws a 22-line live region in place, one row of characters at a time.

**TUI (`src/tui/`).** Screens are drawn at absolute rows of an 80×24 grid (`widgets.rs`); extra width and height go to lists. `mod.rs` owns the event loop, tabs, overlays and global keys (`gg`/`G` = Home/End, Ctrl-D/U half page, `h` toggles `Filter::outside_hsk`). Two input rules are easy to break:
- No box has focus on start: `/` gives the Search box focus and Esc releases the one-letter keys (typing or pasting 汉字 outside a box also opens Search with it). Review never starts a session on arrival; Enter does. While a box has focus its hint sits on the rule above it, because the input method draws composed text over the box and the app sees nothing until it is committed.
- `ime.rs` switches fcitx5/ibus off outside text boxes; Review keeps it off entirely, since answers are letters.

Themes live in `theme.rs` (`dark`/`light` paint their own background with fixed 256-colour indices; `terminal` uses the terminal's palette and DIM), saved as the `theme` setting. CLI colour is only on a terminal without `NO_COLOR`.

**Branding.** `brand.rs` draws the name and the 西 mark (16×8 half-block cells, last stroke red); `docs/brand/` has the README headers.

## Conventions

- `README.md` is short and links to `docs/install.md`, `docs/usage.md`, `docs/troubleshooting.md`. `NOTICE` lists data sources and licences. Update them with any user-visible change.
- Paths follow XDG (`paths.rs`): data in `$XDG_DATA_HOME/xuexi`, downloads in `$XDG_CACHE_HOME/xuexi/downloads`.
- `testutil.rs` builds the fixture dictionary from hand-written mini sources; extend it rather than hitting the network or a real `dictionary.db` in tests.
- Keep to the crates already in `Cargo.toml`; every package build compiles them from source, so a new one needs a clear reason.
