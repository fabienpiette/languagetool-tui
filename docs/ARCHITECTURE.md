# Architecture

This document describes the high-level architecture of `grammar`. If you want to familiarize
yourself with the codebase, you are in the right place. For what the tool does from a user's point
of view, read the README first.

## Bird's Eye View

`grammar` sends text to a LanguageTool server and lets the user decide, issue by issue, which of
the server's suggestions to apply. Text comes in from a file, stdin, the clipboard or a live
editor. The server answers `POST /v2/check` with a list of matches: a position, a message and
zero or more replacements. Fixed text goes out to the file (keeping `FILE.bak`), stdout, the
clipboard or the editor buffer.

There are two runtime flows, and most of the design follows from the difference between them:

```
check / pipe:  read text -> one blocking check -> review screen on that snapshot
               -> fixes::apply once, at the end -> write file / stdout / clipboard

edit:          editor loop --(debounced text)--> worker thread --HTTP--> server
                    ^                                 |
                    +------(response, tagged)---------+   fixes applied to the live buffer
```

In `check` and `pipe` the text never changes while the user decides, so every match offset stays
valid and all accepted fixes are applied in one pass at the end. In `edit` the text changes all the
time, so checks run in the background and a result is only usable while it still describes the
text on screen.

The crate is a library (`grammar::`) with a thin binary, `src/main.rs`, that parses the command
line, loads the config and wires the library pieces together for each subcommand.

## Code Map

Ordered roughly along the runtime flow: entry point, configuration, the server, positions, fixes,
background checks, terminal, screens, then the two side services.

### `src/main.rs`

The binary: `clap` definitions (`Cli`, `Command`) and one `cmd_*` function per subcommand. It
builds `CheckOptions` from the `Config`, runs the one-shot check for `check`/`pipe`, chooses where
to draw (`Target::Stdout` or `Target::Tty`), and does all the I/O around a screen: backups, writing
the file, printing to stdout, copy on quit.

Key items: `cmd_check`, `cmd_pipe`, `pipe_review`, `cmd_edit`, `review_on`.

**Architecture Invariant:** `update` and `__clip-serve` are dispatched before the config is read,
so a broken `config.toml` can never block an update or a clipboard helper.

### `src/config.rs`

`~/.config/grammar/config.toml` (`FileConfig`, every key optional) merged with command-line flags
into a `Config`. Precedence: flag (or `LT_SERVER` for the server), then the file, then defaults.
The server URL loses any trailing `/`.

Key items: `load_file`, `merge`, `DEFAULT_SERVER`.

**Architecture Invariant:** only `main.rs` uses this module. Library code receives plain values
(`CheckOptions`, a server URL), so it can be tested without files.

### `src/api.rs`

The LanguageTool HTTP API v2: serde types for the response (`CheckResponse`, `Match`,
`Replacement`, `Rule`) and a blocking `Client` for `/check` and `/languages`. `/check` is a
form-encoded POST; unset options are not sent.

**Architecture Invariant:** the response types never use `deny_unknown_fields`. Real servers send
fields the swagger spec does not list (`warnings`, `matches[].type`, …).

### `src/offsets.rs`

Converts LanguageTool positions, which are UTF-16 code units (Java strings), into byte indices and
`(row, column)` in the Rust UTF-8 string.

Key items: `utf16_to_byte`, `span`, `row_col`.

### `src/fixes.rs`

What the user decided per match (`Decision`: pending, accept a replacement, skip, ignored) and
`apply`, which turns the original text plus all decisions into the fixed text. `ignore_rule` marks
every match of one rule.

### `src/worker.rs`

A background thread that runs `/check` calls so the editor never blocks on the network. The UI
sends `Request::Check { id, text }` and polls `Response`s with `try_recv()` once per frame. Before
each check the worker drains its queue and keeps only the newest request.

### `src/term.rs`

Terminal setup and teardown: raw mode, alternate screen, a panic hook that restores the terminal,
and the choice of output (`Target::Stdout`, or `/dev/tty` when stdout carries data). `Tui` is the
terminal type every screen draws on. `NoCursorQuery` wraps the backend so crossterm never asks the
terminal for the cursor position (that query writes `ESC[6n` to stdout).

### `src/ui/`

The screens. Each has a state type with `handle_key` and `render(&mut Frame)`, plus a `run` loop;
tests drive the state through `handle_key` without a terminal.

- `review.rs`: the review screen for `check` and `pipe`. `ReviewState` holds the text, one
  `CheckResponse` and a `Decision` per match; `run` returns an `Outcome` (`Apply(text)` or
  `Cancel`). `Walk` is the fix-all walk (`Ctrl-g`).
- `editor.rs`: the live editor for `edit`, built on `ratatui-textarea`. `Editor` owns the text area,
  the `version` counter, the latest check and the fix-all `Walk`. `handle_key` returns an `Action`
  (`Continue`, `Quit`, `Copy(text)`); `run` performs the copy and pumps the worker. `Ctrl-s` writes
  the file directly (`save`, `create_unique`).
- `widgets.rs`: rendering shared by both screens: styles, `marks` and `styled_lines` for the
  highlighted text, `match_panel`, footers (`keys_line`, `walk_footer`, `summary_footer`).

**Architecture Invariant:** nothing under `ui/` holds an `api::Client`. The review screen gets its
`CheckResponse` from `main.rs`; the editor reaches the server only through `worker`.

### `src/clipboard.rs`

System clipboard through `arboard`. On X11 and Wayland the clipboard lives only as long as the
process that set it, so `copy` hands the text to a detached `grammar __clip-serve` (same binary,
`SERVE_ARG`), which serves it until something else is copied. `paste` reads it.

### `src/update.rs`

`grammar update`: asks the GitHub API for the latest release, compares versions (`plan`), downloads
the binary and its `.minisig`, checks the signature against `minisign.pub` (compiled in) and that its
trusted comment names this tag and file (`verify_signature`), then renames it over the running binary
(`replace_exe`). The releases come from `.github/workflows/release.yml`, which builds a static
`x86_64-unknown-linux-musl` binary for each tag `vX.Y.Z` and signs it with minisign; the public key
is `minisign.pub` at the root of the repository.

### `tests/`

`step2.rs` tests the library against an in-process fake HTTP server (a `TcpListener` returning a
canned response) and the recorded response `fixtures/check_emoji.json`, whose text starts with an
emoji so every offset needs the UTF-16 conversion. One test hits a real server and is `#[ignore]`d.

## Invariants

- **Server offsets are never used to slice a string directly.** They are UTF-16 units; every
  conversion goes through `offsets`. Arithmetic on offsets (the editor's fix-all shift) is done in
  UTF-16 units too, and converted at the end.
- **Fixes are computed against the text the check saw.** `fixes::apply` takes the original text and
  applies every accepted replacement in one pass; overlapping fixes keep the earliest start. The
  review screen never edits its text.
- **The editor applies a fix only from a fresh check.** Every edit bumps `version`; a check result is
  fresh only while its `id` equals `version`. The fix-all walk is the one exception: it works on a
  snapshot, shifts later offsets by the length change of the fixes already applied, and blocks
  typing and new checks until it ends.
- **In pipe mode, stdout carries only the text.** The UI draws on `/dev/tty`, crossterm never queries
  the cursor, and on any error `cmd_pipe` prints the original text, so `:%!grammar pipe` can never
  wipe a vim buffer.
- **User text is never lost.** `check` writes `FILE.bak` before overwriting, `pipe` falls back to the
  input, and quitting the editor copies its text; a failed copy only warns.
- **The terminal is always restored**, also on panic (`term::init` installs the hook). Commands call
  `term::restore` as soon as a screen returns, before printing its result.
- **Only `main.rs` and `update.rs` print.** Screens show messages in their footer or status line.
- **The network has two endpoints:** the configured LanguageTool server (only through `api`) and the
  GitHub API (only from `update`).

## Cross-Cutting Concerns

**Errors.** `anyhow` everywhere, with `.context(...)` naming what was being done ("reading FILE",
"checking with SERVER"). Errors reach the user from `main` once the terminal is restored. In the
editor, a failed check shows in red in the text area's title and the loop goes on.

**Concurrency.** No async runtime: `reqwest` is used in blocking mode. The only thread is the
`worker` (two `mpsc` channels); the only other process is the detached clipboard helper. Stale
results are handled by ids, not locks.

**Configuration.** Loaded once in `main` and turned into explicit arguments. The editor's ignored
rules (`i`) last for the session only; `disabled_rules` from the config are sent to the server.

**Testing.** Unit tests sit next to the code (`#[cfg(test)] mod tests`). Screen logic is tested
through `handle_key` (the review screen's rendering also on a `TestBackend`), the editor with
explicit `Instant`s so debounce tests don't sleep. `make ci` (fmt check, clippy with `-D warnings`, tests) is what GitHub Actions runs;
`make test-server` adds the real-server test.

## A Typical Change

Adding a key to the editor, as for `Ctrl-o` (copy):

1. Check the key is free in `ratatui-textarea`, whose own Ctrl bindings are a b c d e f h j k m n p
   r u v w x y. A key handled in `Editor::handle_key` hides the text area's binding for it.
2. Add the arm in `Editor::handle_key` in `src/ui/editor.rs`. If it needs I/O other than saving,
   return a new `Action` variant and perform it in `editor::run`, so `handle_key` stays testable.
3. Add it to the editor footer (the `keys_line` call in `Editor::render`).
4. Test it in the `tests` module of `editor.rs`, through `handle_key`.
5. Document it in the README's Keys section.
