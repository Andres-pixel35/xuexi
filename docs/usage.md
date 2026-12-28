# Using 学西汉语

[Back to the README](../README.md)

- [The full-screen app](#the-full-screen-app)
- [Review](#review)
- [Copying](#copying)
- [Typing Chinese](#typing-chinese)
- [Themes](#themes)
- [Commands](#commands)
- [Your files](#your-files)

## The full-screen app

Run `xuexi`. It needs a window of at least 80×24; a larger window shows longer lists. Press `?` for the keys at any time.

| Key | Action |
| --- | --- |
| `/` | Type in the search box |
| Esc | Leave a text box, so the keys below work; or go back |
| `1` `2` `3` `4` `5` | Search, My list, Review, Progress, Data |
| Up, Down, `j`, `k` | Move in a list |
| `gg`, `G` | Go to the top, the bottom |
| Ctrl-D, Ctrl-U | Move half a page down, up |
| Enter | Open |
| `y` | Copy the selected character, word or phrase to the clipboard ([how](#copying)) |
| `f` or Ctrl-F | Filter by HSK level, by characters or words, and by status (Ctrl-F also works inside a text box) |
| `h` | Show or hide the entries outside HSK (remembered) |
| `l` `k` `n` | Mark learning, known, new (on an open entry or in My list) |
| `q` | Quit (outside a text box); Ctrl-C quits from anywhere |

Press `/` to type in the search box: 汉字, pinyin or English. Esc leaves the box for the one-letter keys, and `/` goes back to it. `k` moves up in lists; on an open entry and in My list it means known.

**On an open entry:**

| Key | Action |
| --- | --- |
| Left, Right (or `m` `w` `e`) | Meanings, words that contain it, example sentences |
| Up, Down | Scroll, or move in the word list (Enter opens a word); `gg`, `G`, Ctrl-D and Ctrl-U too |
| `a` | Play the stroke order |
| `p` | Hide or show the pinyin under example sentences (remembered) |
| Tab, Shift-Tab | Show the next or previous character of a word |
| `+` | More meanings from 汉典 (some archaic), where there are any |

While the strokes play: Space pauses, Left and Right step one stroke, `r` replays, `s` changes the speed, Esc stops.

**Tabs:**

- **Search** shows the whole dictionary until you type. One box takes 汉字, pinyin and English. Each row shows its status (new, learning or known), and the filter can show only some statuses. The panel on the right shows the selected entry, with its characters drawn large when the window is tall enough.
- A one-character entry can be in two lists, as a character and as a word. It shows the lower level, or, when you filter by level, the one that matched the filter. The commands do the same.
- Entries outside HSK (names of people and places, brands, rare words) are hidden until you press `h`. A search that only finds hidden entries lists them and says so.
- **My list** has everything you marked learning or known. Its filter has its own learning and known ticks.
- **Review** says how many cards are due; Enter starts the session.
- **Progress** shows known and learning by HSK level; Enter lists that level.
- **Data** exports and imports your progress. Its paths start with `~/` or `/`, so a file never lands in whatever folder the app was started from.

## Review

Every entry starts as new. `l` makes it a card that is due now.

Review shows how many cards are due and waits: press Enter to start. You see the Chinese and type the pinyin with tone numbers. Spaces are optional, `v` stands for ü, and the neutral tone may be `5` or nothing. A single character accepts any of its readings; a word needs its own. Tab shows a hint.

A right answer shows the meaning and asks you to rate it from 1 (Again) to 4 (Easy). A wrong one counts as Again, and `t` takes it back if you only mistyped. A card becomes known once it would stay remembered for about 21 days. Scheduling uses [FSRS](https://github.com/open-spaced-repetition/fsrs-rs).

## Copying

`y` copies the selected entry's characters: the selected row in Search and My list, or the open entry. On an open entry's word list it copies the selected word.

The app copies with `wl-copy` (from wl-clipboard) on Wayland, or `xclip` or `xsel` on X11, when one is installed. Otherwise it asks the terminal to copy, with the OSC 52 escape sequence, which also works over SSH. Most terminals accept it, including kitty, foot, Alacritty, WezTerm, Ghostty and Konsole; GNOME Terminal and other VTE-based terminals ignore it, and tmux passes it on only with `set -g set-clipboard on`. The footer says which way was used.

## Typing Chinese

The app does not care how 汉字 gets in: paste, fcitx5, ibus, any other input method, or a handwriting tool. Typing or pasting Chinese anywhere outside a text box opens Search with it.

An input method in Chinese mode would swallow the letter keys, so the app switches fcitx5 or ibus off outside text boxes and during review, and restores it when you go back to typing or quit. With other input methods, use their own toggle key.

## Themes

Press `?`, then `t`, to switch between:

- **dark** (the default) and **light**: the app paints its own background, so it reads the same on transparent, light and dark terminals.
- **terminal**: your terminal's own background and colours. Faint text uses your terminal's text colour, dimmed.

The choice is saved. The one-shot commands always use your terminal's colours, and plain text when `NO_COLOR` is set or the output is not a terminal.

## Commands

Every command prints plain text and works in pipes; `search --json` gives output for scripts.

| Command | Does |
| --- | --- |
| `xuexi` | Opens the full-screen app |
| `xuexi setup [--update] [--keep-downloads]` | Downloads the data and builds the dictionary ([details](install.md#setup-and-the-dictionary-data)) |
| `xuexi search <text> [--hsk 1,3,5] [--limit N \| --all] [--json]` | Searches |
| `xuexi show <hanzi>` | Prints one entry |
| `xuexi strokes <hanzi> [--speed slow\|normal\|fast]` | Animates the stroke order in place (Ctrl-C, Esc or `q` stops). Each Chinese character is drawn, whether or not the text is a dictionary word; spaces and punctuation keep their place (punctuation is drawn as large as the characters), and as many characters share a row as the window fits. Quote text with spaces: `xuexi strokes '你好， 朋友'` |
| `xuexi list [--hsk 1,3,5] [--status learning,known] [--type char\|word]` | Prints the sorted, filtered list. `--status new` is everything you have not marked |
| `xuexi mark <hanzi> learning\|known\|new [--pinyin hao4]` | Sets a status |
| `xuexi stats` | Counts by HSK level. A one-character word such as 爱 counts as a character and as a word |
| `xuexi export --format csv\|json -o <path>` | Exports progress and review history |
| `xuexi import <path> [--dry-run]` | Imports, merging with what you have; rows for entries not in the dictionary, or dated more than a day in the future, are skipped and listed. `--dry-run` only shows what would change |

```sh
xuexi search yi1 --hsk 1,2
xuexi search 我喜欢学中文
xuexi list --hsk 3 --type word | less
xuexi export --format json -o ~/backup/xuexi.json
```

### Import file format

An export is always accepted as it is. To write your own file, use one of these:

- **CSV:** a folder with `progress.csv`, `reviews.csv` or both, or a single `.csv` file. The first line is a header, and its column names (not their order) decide what the file is. A file with a `reviewed_at` column holds reviews. One with a `status` column holds progress. Extra columns are ignored.
- **JSON:** a file ending in `.json` or starting with `{`, with `format_version` set to `1` and the lists `items` and `reviews`. Either list may be left out.

```json
{
  "format_version": 1,
  "items": [
    { "kind": "word", "hanzi": "爱人", "pinyin": "ai4 ren5", "status": "learning", "status_changed_at": "2026-12-13T18:58:07Z" }
  ],
  "reviews": [
    { "kind": "word", "hanzi": "爱人", "pinyin": "ai4 ren5", "reviewed_at": "2026-12-13T19:00:00Z", "typed": "ai4ren", "correct": true, "rating": 3 }
  ]
}
```

The same data as CSV, `progress.csv`:

```csv
kind,hanzi,pinyin,status,status_changed_at
word,爱人,ai4 ren5,learning,2026-12-13T18:58:07Z
```

and `reviews.csv`:

```csv
kind,hanzi,pinyin,reviewed_at,typed,correct,rating
word,爱人,ai4 ren5,2026-12-13T19:00:00Z,ai4ren,true,3
```

| Field | Progress (`items`) | Reviews | Accepted values |
| --- | --- | --- | --- |
| `kind` | yes | yes | `char` or `word`. The dictionary's own kind is used either way |
| `hanzi` | yes | yes | Simplified characters, as in the dictionary |
| `pinyin` | yes | yes | The CC-CEDICT reading, with syllables split by spaces and tone numbers: `ai4 ren5`, `lv4`. Case doesn't matter, and `u:` is the same as `v` |
| `status` | yes | | `new`, `learning` or `known` |
| `status_changed_at`, `reviewed_at` | yes | yes | UTC time, like `2026-12-13T18:58:07Z`. Fractions of a second and other offsets are accepted |
| `typed` | | yes | The answer typed. It may be empty |
| `correct` | | yes | `true` or `false` |
| `rating` | | yes | `1` (Again) to `4` (Easy) |
| `due_at`, `stability`, `difficulty` | optional | | Ignored on import. They are worked out again from the reviews |

The import skips and lists any row that is malformed, that has no matching hanzi and reading in the dictionary, or that is dated more than a day in the future. Everything else is merged:
- A review you already have (same entry, same time) is not added again.
- For each entry, the newer `status_changed_at` wins.
- An entry that has reviews but no status becomes learning.

## Your files

| File | What it is |
| --- | --- |
| `~/.local/share/xuexi/dictionary.db` | The dictionary. Only setup writes to it |
| `~/.local/share/xuexi/user.db` | Your statuses, reviews and settings. Setup never touches it |
| `~/.cache/xuexi/downloads/` | Setup's downloads, deleted once the dictionary is built unless you pass `--keep-downloads` |

The paths follow `XDG_DATA_HOME` and `XDG_CACHE_HOME` when they are set. Back up your progress with `xuexi export` or the Data tab.
