# Troubleshooting

[Back to the README](../README.md)

Every start checks the dictionary first. When something is wrong, xuexi says what and what to do, and it never deletes or overwrites your progress file.

## Text is hard to read

Press `?`, then `t`, to change the theme. **dark** and **light** paint their own background, which helps on transparent terminals and on unusual colour schemes. **terminal** uses your terminal's colours. See [Themes](usage.md#themes).

## Empty boxes instead of 汉字 or stroke drawings

- **汉字 show as boxes:** no Chinese font is installed. Run `fc-list :lang=zh family`; if it prints nothing, install `noto-fonts-cjk` (Arch), `fonts-noto-cjk` (Debian, Ubuntu) or `google-noto-sans-cjk-fonts` (Fedora).
- **Stroke drawings show as boxes:** the terminal does not draw "sextant" block characters. kitty, foot, Ghostty, WezTerm, Konsole, Alacritty and GNOME Terminal do. In others, use a font that has them.

## Lines, the 西 logo or columns are broken or shifted

The terminal draws "ambiguous-width" characters, such as `─`, `│` and the logo's `▀▄█`, two columns wide, a setting some Chinese, Japanese and Korean setups turn on. Set it back to narrow: in GNOME Terminal, Preferences › your profile › Compatibility › Ambiguous-width characters › Narrow; in xterm, leave out `-cjk_width`. 汉字 stay two columns wide either way.

## Letter keys do nothing, or type Chinese

An input method in Chinese mode is taking the keys. xuexi switches fcitx5 and ibus off outside text boxes; with other input methods, switch to English yourself. In kitty, ibus may need `GLFW_IM_MODULE=ibus`.

## Messages

| Message | What to do |
| --- | --- |
| The dictionary is not set up yet | Run `xuexi setup`, or start `xuexi` and answer the question |
| The dictionary file is damaged | Run `xuexi setup`: it rebuilds the dictionary. Your progress is in another file and is not touched |
| The dictionary was built by another version | Run `xuexi setup` to rebuild it for this version |
| … could not be reached. Check that this computer is connected to the internet | Connect and retry. Quitting changes nothing; downloads that finished are kept for the next try |
| Your progress file … could not be opened / is damaged | Keep a copy of the file, move it away (the app then starts a new one), and import your last export |
| The full-screen app needs a terminal | You ran `xuexi` with input or output redirected. Use the commands instead (`xuexi --help`) |
| This terminal is W×H | Make the window at least 80×24, or lower the font size |

If something else goes wrong, the message names the file or site involved. Please report it, with the message, as an issue.
