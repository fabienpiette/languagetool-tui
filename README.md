# grammar

A terminal UI for a [LanguageTool](https://languagetool.org) server, built with
[ratatui](https://ratatui.rs).

```sh
make install        # installs grammar into ~/.local/bin (PREFIX=... to change)
```

Or take the static Linux x86_64 binary, `grammar-x86_64-unknown-linux-musl`, from the
[releases](https://github.com/fabienpiette/languagetool-tui/releases). Pushing a tag `vX.Y.Z` that
matches the version in `Cargo.toml` publishes a new release.

## Usage

| Command | What it does |
|---|---|
| `grammar check FILE` | Review the issues one by one, then write the accepted fixes back. The original is kept as `FILE.bak`. |
| `grammar pipe` | Read stdin, review, print the fixed text to stdout. Draws on `/dev/tty`, so it works as a filter: `:%!grammar pipe` in vim. Quitting prints the text unchanged. Clean text is printed straight back without opening the UI. |
| `grammar pipe --clipboard` | Same, from and back to the clipboard. |
| `grammar edit [FILE]` | Live editor: the text is re-checked 800 ms after you stop typing. Without FILE, the first save creates `grammar-YYYY-MM-DD-HHMM.txt` in the current folder. |
| `grammar update` | Replace the `grammar` binary with the latest [release](https://github.com/fabienpiette/languagetool-tui/releases), after checking its SHA-256. `--check` only says whether there is one. Linux x86_64 only. |

Global options: `--server URL` (or `LT_SERVER`), `-l/--language CODE` (default `auto`),
`--level picky`, `--mother-tongue CODE`.

### Keys

**Review** (`check`, `pipe`): `1`–`9` accept a suggestion · `s`/Space skip · `i` ignore the rule ·
`u` undo · `n`/`p` (or arrows, `j`/`k`) next/previous · `w`/Enter apply · `q`/Esc quit (asks once
if fixes were accepted). `Ctrl-g` fixes all: it goes through the issues from the first one,
accepts every issue with a single suggestion on its own, and stops on each issue with several
suggestions (or none) for `1`–`9`, `s` or `i`; `Esc` stops the walk. Nothing is written before `w`.

**Editor** (`edit`): `Ctrl-Space` fix the issue under the cursor (then `1`–`9`, `i` ignore rule) ·
`Ctrl-g` fix all (single suggestions applied on their own, a popup for each issue with several or
none: `1`–`9`, `s` skip, `i` ignore rule, `Esc` stop; every fix can be undone with `Ctrl-u`) ·
`Ctrl-n`/`Ctrl-p` jump to the next/previous issue · `Ctrl-o` copy the whole text to the clipboard ·
`Ctrl-s` save (to a new `./grammar-….txt` when no file was given) · `Ctrl-q` quit (asks once if
unsaved). Other keys edit text (emacs-style bindings from ratatui-textarea).

## Configuration

`~/.config/grammar/config.toml`, every key optional; command-line flags win:

```toml
server = "http://localhost:8081/v2"   # the default; point it at your server
language = "auto"          # or en-US, fr, de-DE…
level = "picky"            # optional
mother_tongue = "fr"       # enables false-friend rules
disabled_rules = ["WHITESPACE_RULE"]
copy_on_quit = false       # don't copy the editor's text to the clipboard on quit (default: true)
```

## Notes

- LanguageTool reports positions in UTF-16 code units; `src/offsets.rs` converts them, so text with
  emoji or other astral characters is fixed at the right place.
- In the editor every occurrence of a flagged word is underlined, not only the flagged one
  (ratatui-textarea can only highlight through a search pattern). The issue list is exact.
- Quitting `grammar edit` copies its text to the clipboard, saved or not, unless `copy_on_quit = false`.
- On X11/Wayland, `--clipboard`, `Ctrl-o` and copy on quit leave a small background `grammar` serving the text until
  something else is copied.

## Development

`make` lists the targets. The usual ones:

```sh
make test           # unit + fake-server tests
LT_SERVER=http://host:8081/v2 make test-server   # also hits a real server
make ci             # fmt-check, clippy -D warnings, tests
make run-check FILE=notes.md
make run-edit [FILE=notes.md]
```

## License

[MIT](LICENSE)
