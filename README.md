<h1 align="center">grammar</h1>

<h3 align="center">Terminal UI for a <a href="https://languagetool.org">LanguageTool</a> server: review a file, filter stdin, or edit with live checking.</h3>

<p align="center">
  <img src="docs/demo.gif" alt="grammar edit: typing a sentence, Ctrl-g fixes the two single-suggestion issues on its own, then asks between goes and went" width="800">
</p>

## Quick Start

You need a LanguageTool server ([how to run one](https://dev.languagetool.org/http-server)); `grammar`
expects it at `http://localhost:8081/v2` unless told otherwise. Then, on Linux x86_64:

```sh
mkdir -p ~/.local/bin
curl -fsSL -o ~/.local/bin/grammar https://github.com/fabienpiette/languagetool-tui/releases/latest/download/grammar-x86_64-unknown-linux-musl
chmod +x ~/.local/bin/grammar
~/.local/bin/grammar --server http://localhost:8081/v2 edit notes.md
```

With `~/.local/bin` on your `PATH`, plain `grammar` works too.

## Features

- **Three ways in:** review a file issue by issue, filter text through it (`:%!grammar pipe` in vim),
  or write in a live editor that re-checks as you type.
- **Fix all with one key:** `Ctrl-g` walks every issue, applies the ones with a single suggestion on
  its own and asks only when there is a choice.
- **Your server, your text:** it talks to the LanguageTool server you point it at, nothing else
  (except `grammar update`, which asks GitHub for the latest release).
- **Emoji-safe:** LanguageTool reports positions in UTF-16 code units; `grammar` converts them, so text
  with emoji or other astral characters is fixed at the right place.
- **Updates itself:** `grammar update` installs the latest release after checking its minisign
  signature against the key built into `grammar`.

## Install

**Release binary** (Linux x86_64): a static `grammar-x86_64-unknown-linux-musl` from the
[releases](https://github.com/fabienpiette/languagetool-tui/releases), as in the Quick Start. It runs on
any x86_64 Linux. Later versions: `grammar update`. Since v0.2.1 each binary is signed with
[minisign](https://jedisct1.github.io/minisign/); to check a download by hand, with
[`minisign.pub`](minisign.pub) from this repository and the release's `.minisig` next to the binary:

```sh
minisign -V -p minisign.pub -m grammar-x86_64-unknown-linux-musl
```

**From source** (Linux; other systems are untested. Rust 1.100, pinned in `.tool-versions`):

```sh
git clone https://github.com/fabienpiette/languagetool-tui.git
cd languagetool-tui
make install        # installs grammar into ~/.local/bin (PREFIX=... to change)
```

## Usage

```sh
grammar check notes.md             # review the issues, write the accepted fixes back
grammar pipe < draft.txt > out.txt # filter: review on the terminal, fixed text on stdout
grammar pipe --clipboard           # same, from and back to the clipboard
grammar edit                       # live editor; Ctrl-s saves to ./grammar-YYYY-MM-DD-HHMM.txt
grammar update --check             # is there a newer release?
```

| Command | What it does |
|---|---|
| `grammar check FILE` | Review the issues one by one, then write the accepted fixes back. The original is kept as `FILE.bak`. |
| `grammar pipe` | Read stdin, review, print the fixed text to stdout. Draws on `/dev/tty`, so it works as a filter: `:%!grammar pipe` in vim. Quitting prints the text unchanged. Clean text is printed straight back without opening the UI. |
| `grammar pipe --clipboard` | Same, from and back to the clipboard. |
| `grammar edit [FILE]` | Live editor: the text is re-checked 800 ms after you stop typing. Without FILE, the first save creates `grammar-YYYY-MM-DD-HHMM.txt` in the current folder. Quitting copies the text to the clipboard, saved or not, unless `copy_on_quit = false`. |
| `grammar update` | Replace the `grammar` binary with the latest [release](https://github.com/fabienpiette/languagetool-tui/releases), after checking its minisign signature (a tampered or older binary is refused). `--check` only says whether there is one. Linux x86_64 only. |

Global options: `--server URL` (or `LT_SERVER`), `-l/--language CODE` (default `auto`),
`--level picky`, `--mother-tongue CODE`. All of them: `grammar --help`.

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

### Configuration

`~/.config/grammar/config.toml`, every key optional; command-line flags win:

```toml
server = "http://localhost:8081/v2"   # the default; point it at your server
language = "auto"          # or en-US, fr, de-DE…
level = "picky"            # optional
mother_tongue = "fr"       # enables false-friend rules
disabled_rules = ["WHITESPACE_RULE"]
copy_on_quit = false       # don't copy the editor's text to the clipboard on quit (default: true)
```

## Known Issues

- In the editor every occurrence of a flagged word is underlined, not only the flagged one
  (ratatui-textarea can only highlight through a search pattern). The issue list is exact.
- On X11/Wayland, `--clipboard`, `Ctrl-o` and copy on quit leave a small background `grammar` serving
  the text until something else is copied: X11 and Wayland clipboards live only as long as the
  program that set them.
- Release binaries, and so `grammar update`, exist for Linux x86_64 only. Other Linux machines build
  from source; macOS and Windows are untested (the clipboard and update code is Unix-only).

## Documentation

- [LanguageTool HTTP API](https://languagetool.org/http-api/swagger-ui/), the API `grammar` calls
- [Running a LanguageTool server](https://dev.languagetool.org/http-server)
- `grammar --help` and `grammar <command> --help`
- [Architecture](docs/ARCHITECTURE.md): how the code is organized, for contributors

## Contributing

Issues and pull requests are welcome. Start with [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for
where things live. `make` lists the targets; the usual ones:

```sh
make test           # unit + fake-server tests
LT_SERVER=http://host:8081/v2 make test-server   # also hits a real server
make ci             # fmt-check, clippy -D warnings, tests (what GitHub Actions runs)
make run-check FILE=notes.md
make run-edit [FILE=notes.md]
```

The UTF-16 offset conversion lives in `src/offsets.rs`. The demo above is recorded with
[vhs](https://github.com/charmbracelet/vhs): `vhs docs/demo.tape`.

Releases: pushing a tag `vX.Y.Z` that matches the version in `Cargo.toml` publishes a new release,
signed with the key in the `MINISIGN_SECRET_KEY` repository secret (public half: `minisign.pub`).

## Acknowledgments

Built on [LanguageTool](https://languagetool.org), [ratatui](https://ratatui.rs) and
[ratatui-textarea](https://crates.io/crates/ratatui-textarea).

## License

[MIT](LICENSE)
