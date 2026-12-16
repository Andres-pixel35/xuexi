# Installation details

[Back to the README](../README.md)

- [What gets downloaded](#what-gets-downloaded)
- [Arch Linux](#arch-linux)
- [Other distributions](#other-distributions)
- [Setup and the dictionary data](#setup-and-the-dictionary-data)
- [Updating](#updating)
- [Uninstalling](#uninstalling)

## Requirements

- Linux, and a terminal window of at least 80×24.
- A Chinese font: `noto-fonts-cjk` on Arch, `fonts-noto-cjk` on Debian and Ubuntu, `google-noto-sans-cjk-fonts` on Fedora. `xuexi setup` checks for one and tells you if it is missing. To check yourself, run `fc-list :lang=zh family`: if it prints nothing, no Chinese font is installed.
- For stroke drawings, a terminal that draws Unicode "sextant" block characters: kitty, foot, Ghostty, WezTerm, Konsole, Alacritty and GNOME Terminal do. Other terminals need a font that has them, or they show empty boxes. The bare Linux console is not supported.
- An internet connection twice: once to build the program, and once for `xuexi setup`.

Nothing else is needed at run time: SQLite and the TLS library are built into the program.

## What gets downloaded

| When | What | Size | Where it goes | Removed by the default commands |
| --- | --- | --- | --- | --- |
| Build | The Rust compiler, if you don't have it | your package manager shows it | system packages | yes on Arch (`makepkg -r`); see below elsewhere |
| Build | Rust libraries (crates) | about 40 MB, 250 MB unpacked | inside the build folder | yes |
| Build | Compiled files | about 600 MB | inside the build folder | yes |
| Build | The source code | under 1 MB | the folder you cloned | yes (`rm -rf xuexi`) |
| `xuexi setup` | Dictionary data | about 95 MB | `~/.cache/xuexi/downloads/` | yes, unless `--keep-downloads` |
| `xuexi setup` | The dictionary it builds | about 110 MB | `~/.local/share/xuexi/dictionary.db` | no: the app needs it |

What stays on your computer is the program (about 15 MB), the dictionary, and your progress file.

## Arch Linux

The PKGBUILD in `packaging/arch` builds a pacman package from the checkout, so pacman knows the files and can remove them.

```sh
git clone --depth 1 https://github.com/Andres-pixel35/xuexi.git
cd xuexi/packaging/arch
makepkg -sirc
cd ../../.. && rm -rf xuexi
```

What the `makepkg` flags do:

- `-s` installs what the build needs (`cargo`, with the Rust compiler) if you don't have it.
- `-i` installs the package it built.
- `-r` removes the build-only packages that `-s` installed. Rust you had before stays.
- `-c` deletes the build files: the crates, the compiled files and the package's work folders.

The build also runs the tests; add `--nocheck` to skip them.

<details>
<summary>Keep the build files</summary>

Use `makepkg -si` instead and keep the folder. The compiled files stay in `packaging/arch/src/` and the built package in `packaging/arch/`, so a later rebuild is faster. Delete them with `rm -rf src pkg *.pkg.tar.*` in that folder.

</details>

## Other distributions

You need Rust 1.95 or newer and a C compiler (for the built-in SQLite):

- Debian, Ubuntu: `sudo apt install build-essential`, then Rust from [rustup](https://rustup.rs) (the packaged one is usually too old).
- Fedora: `sudo dnf install gcc rust cargo`, or rustup if the packaged Rust is older than 1.95.

Check with `cargo --version`.

```sh
git clone --depth 1 https://github.com/Andres-pixel35/xuexi.git
cd xuexi
CARGO_HOME="$PWD/.cargo-home" cargo install --path . --locked --root ~/.local
cd .. && rm -rf xuexi
```

- `CARGO_HOME="$PWD/.cargo-home"` downloads the crates into the clone, so deleting the clone deletes them too.
- `--root ~/.local` puts the program in `~/.local/bin/xuexi`. Most distributions have that folder in your `PATH`; if `xuexi` is not found, add `export PATH="$HOME/.local/bin:$PATH"` to your shell's startup file.
- If you installed Rust only for this, remove it afterwards with `rustup self uninstall` (rustup) or your package manager.

<details>
<summary>Keep the build files</summary>

Leave out the `CARGO_HOME=…` part and keep the folder. The crates then stay in `~/.cargo/registry` and the compiled files in `xuexi/target`, so a later rebuild is faster.

</details>

## Setup and the dictionary data

`xuexi setup` (or the question on first start) downloads the data from hanzidict, CC-CEDICT, ofou/hsk, Tatoeba, Make Me a Hanzi and Unicode, builds the dictionary, and deletes the downloads.

| Command | Does |
| --- | --- |
| `xuexi setup` | Builds the dictionary. Does nothing if it is already complete |
| `xuexi setup --keep-downloads` | Keeps the 95 MB of downloads, so a rebuild (after damage or an update of xuexi) needs no internet |
| `xuexi setup --update` | Downloads the latest data and rebuilds, even if the dictionary is complete |

Sentences, strokes and radicals are optional: if one of them cannot be downloaded, setup offers to go on without it, and running setup later adds it.

## Updating

Pull or clone the new version and run the same install commands again. Your dictionary and progress stay. If the new version needs a different dictionary, the app says so on start and offers to rebuild it.

## Uninstalling

> [!WARNING]
> Deleting `~/.local/share/xuexi` deletes your progress. Export it first if you may want it back: `xuexi export --format json -o ~/xuexi.json`.

| Installed with | Remove the program | Remove the data |
| --- | --- | --- |
| `makepkg` (Arch) | `sudo pacman -Rns xuexi` | `rm -rf ~/.local/share/xuexi ~/.cache/xuexi` |
| `cargo install --root ~/.local` | `cargo uninstall --root ~/.local xuexi` | `rm -rf ~/.local/share/xuexi ~/.cache/xuexi` |
| `cargo install` (no `--root`) | `cargo uninstall xuexi` | `rm -rf ~/.local/share/xuexi ~/.cache/xuexi` |

The data folders follow `XDG_DATA_HOME` and `XDG_CACHE_HOME` when you have set them.

`cargo uninstall` leaves two small bookkeeping files in the install root, `~/.local/.crates.toml` and `~/.local/.crates2.json`. If you installed nothing else with `--root ~/.local`, delete them too: `rm ~/.local/.crates.toml ~/.local/.crates2.json`.
