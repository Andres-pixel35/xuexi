<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme-header-dark.png">
  <img alt="学西汉语 xuexi: offline Chinese study for the Linux terminal" src="docs/brand/readme-header-light.png" width="960">
</picture>

[![CI](https://github.com/Andres-pixel35/xuexi/actions/workflows/ci.yml/badge.svg)](https://github.com/Andres-pixel35/xuexi/actions/workflows/ci.yml)
[![Rust 1.95+](https://img.shields.io/badge/Rust-1.95+-orange?style=flat-square)](https://www.rust-lang.org)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue?style=flat-square)](LICENSE)

[Features](#features) • [Install](#install) • [First run](#first-run) • [Usage](#usage) • [Docs](#documentation)

</div>

Search characters and words by Chinese, pinyin or English, browse the HSK lists, watch stroke order and review with spaced repetition. It runs in a full-screen terminal app, and the same things are available as one-shot commands for scripts. After a one-time setup, everything works offline.

## Features

- **One search box** for 汉字 (simplified or traditional), pinyin (`yi1`, `yī`, `ni hao`, `lv4`) and English. Paste a whole sentence to get the words in it.
- **The full dictionary**: 123,000 entries sorted like a paper dictionary, with an HSK filter (any mix of levels 1 to 6 and 7-9). Entries outside HSK stay hidden until you ask for them.
- **Entries** show every reading, meanings by word type, radical, strokes, traditional form, measure words, words that contain the character, and example sentences with pinyin.
- **Stroke order**, drawn in the terminal and played stroke by stroke, for every character of a word.
- **Review**: type the pinyin, then rate how well you knew it. Cards are scheduled with FSRS.
- **Your progress** stays on your computer and can be exported and imported as CSV or JSON.
- **Themes** with their own background, so text stays readable on transparent and light terminals.

## Install

> [!IMPORTANT]
> Installing from source downloads the Rust compiler (if you don't have it) and about 40 MB of Rust libraries, and needs about 1 GB of free space while it builds. The commands below delete all of that afterwards. [Installation details](docs/install.md) explains each step, how to keep the build files, and how to uninstall.

**Arch Linux** and Arch-based distributions:

```sh
git clone --depth 1 https://github.com/Andres-pixel35/xuexi.git
cd xuexi/packaging/arch
makepkg -sirc          # build, install, then remove build files and build-only packages
cd ../../.. && rm -rf xuexi
```

**Other distributions** (needs Rust 1.95 or newer and a C compiler; see [installation details](docs/install.md#other-distributions)):

```sh
git clone --depth 1 https://github.com/Andres-pixel35/xuexi.git
cd xuexi
CARGO_HOME="$PWD/.cargo-home" cargo install --path . --locked --root ~/.local
cd .. && rm -rf xuexi
```

You also need a Chinese font, such as `noto-fonts-cjk` (Arch), `fonts-noto-cjk` (Debian, Ubuntu) or `google-noto-sans-cjk-fonts` (Fedora).

## First run

```sh
xuexi
```

The first time, the app explains that it needs its dictionary and asks whether to download it now. Setup downloads about 95 MB of open dictionary data once, builds the dictionary in a few seconds, and then deletes the downloaded files. You can also run it yourself:

```sh
xuexi setup                    # does nothing if the dictionary is already complete
xuexi setup --keep-downloads   # keep the 95 MB, so a rebuild needs no internet
xuexi setup --update           # fetch the latest data and rebuild
```

## Usage

The full-screen app needs a window of at least 80×24. Press `?` inside it for every key.

| Key | Action |
| --- | --- |
| `/` | Type in the search box: 汉字, pinyin or English |
| `1` to `5` | Search, My list, Review, Progress, Data (Esc first when in a box) |
| Enter, Esc | Open, go back |
| `h` | Show or hide the entries outside HSK |
| `gg`, `G`, Ctrl-D, Ctrl-U | Top, bottom, half a page down, up |
| `l` `k` `n` | Mark learning, known, new |
| `y` | Copy the selected character, word or phrase |
| `f` | Filter by HSK level, characters or words, and status |
| `a`, Tab | Play the stroke order; next character of a word |
| Left, Right | Meanings, words, example sentences |
| `t` (in `?`) | Change the theme: dark, light, or your terminal's colours |

The same things work as one-shot commands:

```sh
xuexi search yi1 --hsk 1,2      # pinyin, Chinese or English
xuexi show 学                    # one entry
xuexi strokes 爱好               # animate the stroke order
xuexi mark 绿 learning           # add to your review cards
xuexi export --format json -o ~/backup/xuexi.json
```

<details>
<summary>All commands</summary>

| Command | Does |
| --- | --- |
| `xuexi` | Opens the full-screen app |
| `xuexi setup [--update] [--keep-downloads]` | Downloads the data and builds the dictionary |
| `xuexi search <text> [--hsk 1,3,5] [--limit N \| --all] [--json]` | Searches |
| `xuexi show <hanzi>` | Prints one entry |
| `xuexi strokes <hanzi> [--speed slow\|normal\|fast]` | Animates the stroke order in place |
| `xuexi list [--hsk 1,3,5] [--status learning,known] [--type char\|word]` | Prints the sorted, filtered list |
| `xuexi mark <hanzi> learning\|known\|new [--pinyin hao4]` | Sets a status |
| `xuexi stats` | Counts by HSK level |
| `xuexi export --format csv\|json -o <path>` | Exports progress and review history |
| `xuexi import <path> [--dry-run]` | Imports, merging with what you have |

</details>

## Documentation

- [Installation details](docs/install.md): what gets downloaded and where, keeping the build files, updating, uninstalling.
- [Using 学西汉语](docs/usage.md): every key, how review works, typing Chinese, themes, your files.
- [Troubleshooting](docs/troubleshooting.md): unreadable colours, empty boxes, input methods, error messages.
- [NOTICE](NOTICE): where the dictionary data comes from, and its licences.
