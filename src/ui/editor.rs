//! Live editor: a text area that is re-checked shortly after you stop typing, with the issues
//! listed beside it. Used by `grammar edit [FILE]`.
//!
//! Every edit bumps `version`. After [`DEBOUNCE`] without edits the text is sent to the worker
//! with `id = version`. A result is *fresh* only while its id still equals `version`; fixes are
//! applied only from a fresh result, because its offsets point into exactly the current text.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState};
use ratatui_textarea::{CursorMove, TextArea, WrapMode};

use crate::api::{CheckResponse, Match};
use crate::clipboard;
use crate::fixes::Decision;
use crate::offsets;
use crate::term::Tui;
use crate::ui::widgets;
use crate::worker::{Request, Response, Worker};

pub const DEBOUNCE: Duration = Duration::from_millis(800);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Continue,
    Quit,
    /// Ctrl-o: put this text on the clipboard (done by [`run`], so the editor stays testable).
    Copy(String),
}

pub struct Editor<'a> {
    pub textarea: TextArea<'a>,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub status: Option<String>,
    version: u64,
    sent_version: u64,
    last_edit: Instant,
    /// The last result: its version, the exact text it was computed on, and the visible matches.
    check: Option<Checked>,
    error: Option<String>,
    ignored_rules: HashSet<String>,
    list: ListState,
    popup: bool,
    confirm_quit: bool,
    /// The Ctrl-g "fix all" walk while it runs.
    walk: Option<Walk>,
}

/// Ctrl-g: go through a snapshot of the issues in text order. Fixes are applied to the text
/// as the walk goes, without re-checking, so the offsets of the issues still ahead are shifted
/// by `delta`, the change in UTF-16 length caused by the fixes applied so far.
struct Walk {
    /// Visible matches of the fresh check, sorted by offset (offsets in the original text).
    matches: Vec<Match>,
    /// Index of the match being handled.
    next: usize,
    delta: isize,
    /// End of the last applied fix, in original UTF-16 units: a later overlapping match is skipped.
    last_end: usize,
    auto: usize,
    chosen: usize,
    skipped: usize,
}

impl Walk {
    fn summary(&self) -> String {
        format!(
            "Fixed {} ({} automatically), skipped {}.",
            self.auto + self.chosen,
            self.auto,
            self.skipped
        )
    }

    /// Offset of `m` in the current text.
    fn shifted(&self, m: &Match) -> usize {
        m.offset.saturating_add_signed(self.delta)
    }
}

struct Checked {
    version: u64,
    text: String,
    response: CheckResponse,
    visible: Vec<Match>,
}

impl<'a> Editor<'a> {
    pub fn new(text: &str, path: Option<PathBuf>) -> Self {
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        let mut textarea = TextArea::new(lines);
        textarea.set_wrap_mode(WrapMode::WordOrGlyph);
        textarea.set_search_style(widgets::ERROR);
        textarea.set_cursor_line_style(Style::new());
        Self {
            textarea,
            path,
            dirty: false,
            status: None,
            version: 1,
            sent_version: 0,
            // Check the initial text right away.
            last_edit: Instant::now()
                .checked_sub(DEBOUNCE)
                .unwrap_or_else(Instant::now),
            check: None,
            error: None,
            ignored_rules: HashSet::new(),
            list: ListState::default(),
            popup: false,
            confirm_quit: false,
            walk: None,
        }
    }

    pub fn text(&self) -> String {
        self.textarea.lines().join("\n")
    }

    /// Cursor as (row, column in chars), the same shape as [`offsets::row_col`].
    fn cursor(&self) -> (usize, usize) {
        let c = self.textarea.cursor();
        (c.0, c.1)
    }

    fn fresh(&self) -> Option<&Checked> {
        self.check.as_ref().filter(|c| c.version == self.version)
    }

    fn edited(&mut self, now: Instant) {
        self.version += 1;
        self.dirty = true;
        self.last_edit = now;
        self.popup = false;
    }

    /// The request to send now, if the text changed and the user paused long enough.
    pub fn tick(&mut self, now: Instant) -> Option<Request> {
        // A walk edits the text step by step; its offsets don't need, and a result would not
        // match, the half-fixed text. The walk asks for a re-check when it ends.
        if self.walk.is_some()
            || self.sent_version == self.version
            || now.duration_since(self.last_edit) < DEBOUNCE
        {
            return None;
        }
        self.sent_version = self.version;
        Some(Request::Check {
            id: self.version,
            text: self.text(),
        })
    }

    pub fn on_response(&mut self, resp: Response) {
        let Response::Checked { id, result } = resp;
        // Older than what we already hold: drop.
        if self.check.as_ref().is_some_and(|c| c.version > id) {
            return;
        }
        match result {
            Ok(response) => {
                self.error = None;
                // Only a fresh result knows the text it was computed on.
                if id != self.version {
                    return;
                }
                let text = self.text();
                let visible = self.visible_matches(&response);
                self.check = Some(Checked {
                    version: id,
                    text,
                    response,
                    visible,
                });
                self.refresh_highlight();
                self.select_near_cursor();
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn visible_matches(&self, response: &CheckResponse) -> Vec<Match> {
        response
            .matches
            .iter()
            .filter(|m| {
                m.rule
                    .as_ref()
                    .is_none_or(|r| !self.ignored_rules.contains(&r.id))
            })
            .cloned()
            .collect()
    }

    /// Underline error words through the text area's search highlighting (it cannot style
    /// arbitrary ranges). Every occurrence of an error word is underlined, not only the flagged one.
    fn refresh_highlight(&mut self) {
        let pattern = self
            .check
            .as_ref()
            .map(|c| highlight_pattern(&c.text, &c.visible))
            .unwrap_or_default();
        let _ = self.textarea.set_search_pattern(pattern);
    }

    fn select_near_cursor(&mut self) {
        let Some(c) = self.fresh() else { return };
        if c.visible.is_empty() {
            self.list.select(None);
            return;
        }
        let cursor = self.cursor();
        let idx = c
            .visible
            .iter()
            .position(|m| row_col_of(&c.text, m) >= cursor)
            .unwrap_or(0);
        self.list.select(Some(idx));
    }

    fn jump_to_selected(&mut self) {
        let Some(c) = self.fresh() else { return };
        let Some(m) = self.list.selected().and_then(|i| c.visible.get(i)) else {
            return;
        };
        let (row, col) = row_col_of(&c.text, m);
        let (row, col) = (
            u16::try_from(row).unwrap_or(u16::MAX),
            u16::try_from(col).unwrap_or(u16::MAX),
        );
        self.textarea.move_cursor(CursorMove::Jump(row, col));
    }

    fn select_step(&mut self, forward: bool) {
        let n = self.fresh().map_or(0, |c| c.visible.len());
        if n == 0 {
            self.status = Some(
                if self.fresh().is_some() {
                    "No issues."
                } else {
                    "Checking…"
                }
                .into(),
            );
            return;
        }
        let i = self.list.selected().unwrap_or(0);
        self.list.select(Some(if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        }));
        self.jump_to_selected();
    }

    /// Replace `utf16_len` units at `utf16_offset` of the current text with `rep`, through the
    /// text area's own edit calls so the change can be undone.
    fn replace_at(&mut self, utf16_offset: usize, utf16_len: usize, rep: &str) {
        let text = self.text();
        let sp = offsets::span(&text, utf16_offset, utf16_len);
        let chars = text[sp.start..sp.end].chars().count();
        self.jump_to(&text, sp.start);
        self.textarea.delete_str(chars);
        self.textarea.insert_str(rep);
    }

    fn jump_to(&mut self, text: &str, byte: usize) {
        let (row, col) = offsets::row_col(text, byte);
        self.textarea.move_cursor(CursorMove::Jump(
            u16::try_from(row).unwrap_or(u16::MAX),
            u16::try_from(col).unwrap_or(u16::MAX),
        ));
    }

    /// Replace the selected match with its replacement `r`.
    fn accept(&mut self, r: usize, now: Instant) {
        let Some(c) = self.fresh() else { return };
        let Some(m) = self.list.selected().and_then(|i| c.visible.get(i)) else {
            return;
        };
        let Some(rep) = m.replacements.get(r).map(|x| x.value.clone()) else {
            return;
        };
        let (offset, length) = (m.offset, m.length);
        self.replace_at(offset, length, &rep);
        self.edited(now);
        // Re-check right away so the next fix can follow quickly.
        self.last_edit = now.checked_sub(DEBOUNCE).unwrap_or(now);
    }

    fn ignore_selected_rule(&mut self) {
        let Some(c) = self.fresh() else { return };
        let Some(id) = self
            .list
            .selected()
            .and_then(|i| c.visible.get(i))
            .and_then(|m| m.rule.as_ref())
            .map(|r| r.id.clone())
        else {
            return;
        };
        self.ignored_rules.insert(id);
        self.refresh_visible();
        self.select_near_cursor();
        self.popup = false;
    }

    /// Re-filter the cached matches after `ignored_rules` changed. No re-check follows an ignore
    /// alone (the text did not change), so the list and the highlight must be updated here.
    fn refresh_visible(&mut self) {
        if let Some(mut c) = self.check.take() {
            c.visible = self.visible_matches(&c.response);
            self.check = Some(c);
        }
        self.refresh_highlight();
    }

    fn no_result_status(&mut self) {
        self.status = Some(
            if self.fresh().is_some() {
                "No issues."
            } else {
                "Checking…"
            }
            .into(),
        );
    }

    /// Start the Ctrl-g walk from the first issue in the text.
    fn start_walk(&mut self, now: Instant) {
        let Some(c) = self.fresh().filter(|c| !c.visible.is_empty()) else {
            self.no_result_status();
            return;
        };
        let mut matches = c.visible.clone();
        matches.sort_by_key(|m| m.offset);
        self.walk = Some(Walk {
            matches,
            next: 0,
            delta: 0,
            last_end: 0,
            auto: 0,
            chosen: 0,
            skipped: 0,
        });
        self.walk_step(now);
    }

    /// Apply single-suggestion matches from the walk's position on; stop with the popup open on
    /// the first match with zero or several suggestions, or end the walk.
    fn walk_step(&mut self, now: Instant) {
        loop {
            let Some(w) = self.walk.as_mut() else { return };
            let Some(m) = w.matches.get(w.next).cloned() else {
                self.finish_walk(now);
                return;
            };
            let ignored = m
                .rule
                .as_ref()
                .is_some_and(|r| self.ignored_rules.contains(&r.id));
            if ignored || m.offset < w.last_end {
                w.next += 1;
                continue;
            }
            if let [only] = m.replacements.as_slice() {
                self.apply_in_walk(&m, &only.value.clone(), now);
                let w = self.walk.as_mut().expect("walk");
                w.auto += 1;
                w.next += 1;
                continue;
            }
            let start = w.shifted(&m);
            let text = self.text();
            let byte = offsets::utf16_to_byte(&text, start);
            self.jump_to(&text, byte);
            self.popup = true;
            return;
        }
    }

    fn apply_in_walk(&mut self, m: &Match, rep: &str, now: Instant) {
        let Some(start) = self.walk.as_ref().map(|w| w.shifted(m)) else {
            return;
        };
        self.replace_at(start, m.length, rep);
        self.edited(now);
        let w = self.walk.as_mut().expect("walk");
        let rep_len = isize::try_from(rep.encode_utf16().count()).unwrap_or(isize::MAX);
        let old_len = isize::try_from(m.length).unwrap_or(isize::MAX);
        w.delta += rep_len - old_len;
        w.last_end = m.offset + m.length;
    }

    fn finish_walk(&mut self, now: Instant) {
        let Some(w) = self.walk.take() else { return };
        self.popup = false;
        self.status = Some(w.summary());
        // Re-check the fixed text right away.
        self.last_edit = now.checked_sub(DEBOUNCE).unwrap_or(now);
    }

    /// Keys while the walk waits on a match. Every key is the walk's: typing would move the
    /// text under the shifted offsets.
    fn walk_key(&mut self, code: KeyCode, now: Instant) {
        let Some(m) = self
            .walk
            .as_ref()
            .and_then(|w| w.matches.get(w.next))
            .cloned()
        else {
            return;
        };
        match code {
            KeyCode::Char(c @ '1'..='9') => {
                if let Some(rep) = m.replacements.get(c as usize - '1' as usize) {
                    self.apply_in_walk(&m, &rep.value.clone(), now);
                    let w = self.walk.as_mut().expect("walk");
                    w.chosen += 1;
                    w.next += 1;
                    self.walk_step(now);
                }
            }
            KeyCode::Char('s') | KeyCode::Char(' ') => {
                let w = self.walk.as_mut().expect("walk");
                w.skipped += 1;
                w.next += 1;
                self.walk_step(now);
            }
            KeyCode::Char('i') => {
                if let Some(r) = &m.rule {
                    self.ignored_rules.insert(r.id.clone());
                    self.refresh_visible();
                }
                let w = self.walk.as_mut().expect("walk");
                w.skipped += 1;
                w.next += 1;
                self.walk_step(now);
            }
            KeyCode::Esc => self.finish_walk(now),
            _ => {}
        }
    }

    /// Save to the file being edited, or, when `grammar edit` was started without one, to a new
    /// `grammar-YYYY-MM-DD-HHMM.txt` in the current folder (which later saves keep using).
    pub fn save(&mut self) -> Result<()> {
        self.save_in(Path::new("."))
    }

    fn save_in(&mut self, dir: &Path) -> Result<()> {
        if let Some(path) = &self.path {
            std::fs::write(path, self.text())
                .with_context(|| format!("writing {}", path.display()))?;
            self.status = Some(format!("Saved {}.", path.display()));
        } else {
            let stem = format!("grammar-{}", chrono::Local::now().format("%Y-%m-%d-%H%M"));
            let (path, mut file) = create_unique(dir, &stem, "txt")
                .with_context(|| format!("creating a file in {}", dir.display()))?;
            file.write_all(self.text().as_bytes())
                .with_context(|| format!("writing {}", path.display()))?;
            self.status = Some(format!("Saved {} (new file).", path.display()));
            self.path = Some(path);
        }
        self.dirty = false;
        Ok(())
    }

    pub fn handle_key(&mut self, key: KeyEvent, now: Instant) -> Result<Action> {
        if key.kind != KeyEventKind::Press {
            return Ok(Action::Continue);
        }
        let quitting = std::mem::take(&mut self.confirm_quit);
        self.status = None;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        if self.walk.is_some() {
            self.walk_key(key.code, now);
            return Ok(Action::Continue);
        }

        if self.popup {
            match key.code {
                KeyCode::Char(c @ '1'..='9') => self.accept(c as usize - '1' as usize, now),
                KeyCode::Char('i') => self.ignore_selected_rule(),
                KeyCode::Char('n') | KeyCode::Down => self.select_step(true),
                KeyCode::Char('p') | KeyCode::Up => self.select_step(false),
                _ => self.popup = false,
            }
            return Ok(Action::Continue);
        }

        match key.code {
            KeyCode::Char('q') if ctrl => {
                if !self.dirty || quitting {
                    return Ok(Action::Quit);
                }
                self.confirm_quit = true;
                self.status = Some("Unsaved changes: Ctrl-q again to quit, Ctrl-s to save.".into());
            }
            KeyCode::Char('s') if ctrl => self.save()?,
            KeyCode::Char('g') if ctrl => self.start_walk(now),
            KeyCode::Char('o') if ctrl => return Ok(Action::Copy(self.text())),
            KeyCode::Char('n') if ctrl => self.select_step(true),
            KeyCode::Char('p') if ctrl => self.select_step(false),
            KeyCode::Char(' ') if ctrl => {
                if self.fresh().is_some_and(|c| !c.visible.is_empty()) {
                    self.select_at_cursor();
                    self.popup = true;
                } else {
                    self.no_result_status();
                }
            }
            _ => {
                if self.textarea.input(key) {
                    self.edited(now);
                }
            }
        }
        Ok(Action::Continue)
    }

    /// Select the match under the cursor, else keep the current selection.
    fn select_at_cursor(&mut self) {
        let Some(c) = self.fresh() else { return };
        let cursor = self.cursor();
        let hit = c.visible.iter().position(|m| {
            let sp = offsets::span(&c.text, m.offset, m.length);
            let start = offsets::row_col(&c.text, sp.start);
            let end = offsets::row_col(&c.text, sp.end);
            start <= cursor && cursor <= end
        });
        if let Some(i) = hit {
            self.list.select(Some(i));
        } else if self.list.selected().is_none() {
            self.list.select(Some(0));
        }
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let [main, footer] =
            Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).areas(frame.area());
        let [edit_area, list_area] =
            Layout::horizontal([Constraint::Min(20), Constraint::Length(40)]).areas(main);

        // File name only: a long path would push the [+] marker out of the title.
        let name = self.path.as_ref().map_or("untitled".to_string(), |p| {
            p.file_name().map_or_else(
                || p.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        });
        let dirty = if self.dirty { " [+]" } else { "" };
        let state = if let Some(e) = &self.error {
            Span::styled(format!(" error: {e} "), Style::new().fg(Color::Red))
        } else if self.fresh().is_some() {
            let lang = self
                .check
                .as_ref()
                .map(|c| c.response.language.code.clone())
                .unwrap_or_default();
            Span::styled(format!(" {lang} "), widgets::MUTED)
        } else {
            Span::styled(" checking… ", Style::new().fg(Color::Yellow))
        };
        self.textarea.set_block(
            Block::bordered()
                .title(format!(" {name}{dirty} "))
                .title(Line::from(state).right_aligned()),
        );
        frame.render_widget(&self.textarea, edit_area);

        // Issues list.
        let fresh = self.fresh().is_some();
        let items: Vec<ListItem> = self
            .check
            .as_ref()
            .map(|c| {
                c.visible
                    .iter()
                    .map(|m| {
                        let sp = offsets::span(&c.text, m.offset, m.length);
                        let (row, col) = offsets::row_col(&c.text, sp.start);
                        let word = c.text[sp.start..sp.end].replace('\n', "⏎");
                        let msg = m
                            .short_message
                            .clone()
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| m.message.clone());
                        ListItem::new(vec![
                            Line::from(vec![
                                Span::styled(format!("{}:{} ", row + 1, col + 1), widgets::MUTED),
                                Span::styled(word, widgets::ERROR),
                            ]),
                            Line::styled(
                                format!("  {msg}"),
                                if fresh { Style::new() } else { widgets::MUTED },
                            ),
                        ])
                    })
                    .collect()
            })
            .unwrap_or_default();
        let count = self.check.as_ref().map_or(0, |c| c.visible.len());
        let list = List::new(items)
            .block(Block::bordered().title(format!(" Issues ({count}) ")))
            .highlight_style(Style::new().bg(Color::DarkGray));
        frame.render_stateful_widget(list, list_area, &mut self.list);

        // Fix popup: the walk's match while walking (the check is stale then), else the selection.
        if let Some(w) = &self.walk
            && self.popup
            && let Some(m) = w.matches.get(w.next)
        {
            let area = popup_area(edit_area, 7);
            frame.render_widget(Clear, area);
            frame.render_widget(widgets::match_panel(m, Decision::Pending), area);
        } else if self.popup
            && let Some(c) = self.fresh()
            && let Some(m) = self.list.selected().and_then(|i| c.visible.get(i))
        {
            let area = popup_area(edit_area, 7);
            frame.render_widget(Clear, area);
            frame.render_widget(widgets::match_panel(m, Decision::Pending), area);
        }

        let line = if let Some(s) = &self.status {
            Line::styled(s.clone(), Style::new().fg(Color::Yellow))
        } else if let Some(w) = &self.walk {
            widgets::walk_footer(w.next + 1, w.matches.len())
        } else if self.popup {
            widgets::keys_line(&[
                ("1-9", "apply"),
                ("i", "ignore rule"),
                ("n/p", "next/prev"),
                ("any key", "close"),
            ])
        } else {
            widgets::keys_line(&[
                ("^Space", "fix"),
                ("^g", "fix all"),
                ("^o", "copy"),
                ("^n/^p", "next/prev issue"),
                ("^s", "save"),
                ("^q", "quit"),
            ])
        };
        frame.render_widget(line, footer);
    }
}

/// Create `dir/stem.ext`, or `dir/stem-2.ext`, `-3`… when taken. `create_new` makes the
/// check and the creation one step, so an existing file is never truncated.
pub fn create_unique(dir: &Path, stem: &str, ext: &str) -> std::io::Result<(PathBuf, File)> {
    for n in 1..=999 {
        let name = if n == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem}-{n}.{ext}")
        };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("{stem}.{ext} to {stem}-999.{ext} all exist"),
    ))
}

fn row_col_of(text: &str, m: &Match) -> (usize, usize) {
    offsets::row_col(text, offsets::span(text, m.offset, m.length).start)
}

/// Regex alternation of the flagged words, for the text area's search highlight. Skips matches
/// without a letter or digit (punctuation, spaces) so they don't light up the whole text.
pub fn highlight_pattern(text: &str, matches: &[Match]) -> String {
    let mut words: Vec<String> = matches
        .iter()
        .map(|m| {
            let sp = offsets::span(text, m.offset, m.length);
            text[sp.start..sp.end].to_string()
        })
        .filter(|w| !w.contains('\n') && w.chars().any(char::is_alphanumeric))
        .collect();
    words.sort();
    words.dedup();
    words
        .iter()
        .map(|w| {
            let b = |c: Option<char>| {
                if c.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    r"\b"
                } else {
                    ""
                }
            };
            format!(
                "{}{}{}",
                b(w.chars().next()),
                regex::escape(w),
                b(w.chars().last())
            )
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn popup_area(area: Rect, height: u16) -> Rect {
    let [v] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::End)
        .areas(area.inner(ratatui::layout::Margin::new(1, 1)));
    v
}

/// Run the editor until the user quits; returns the final text.
pub fn run(tui: &mut Tui, mut editor: Editor, worker: &Worker) -> Result<String> {
    loop {
        tui.draw(|f| editor.render(f))?;
        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
        {
            match editor.handle_key(key, Instant::now())? {
                Action::Quit => return Ok(editor.text()),
                Action::Copy(text) => {
                    editor.status = Some(match clipboard::copy(&text) {
                        Ok(()) => format!(
                            "Copied {} characters to the clipboard.",
                            text.chars().count()
                        ),
                        Err(e) => format!("Copy failed: {e:#}"),
                    });
                }
                Action::Continue => {}
            }
        }
        if let Some(req) = editor.tick(Instant::now()) {
            worker.tx.send(req).context("check worker stopped")?;
        }
        while let Ok(resp) = worker.rx.try_recv() {
            editor.on_response(resp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/check_emoji.json");
    const TEXT: &str = "😀 Ths is a tset. He go to school yesterday.";

    fn checked(ed: &mut Editor, id: u64) {
        let r: CheckResponse = serde_json::from_str(FIXTURE).unwrap();
        ed.on_response(Response::Checked { id, result: Ok(r) });
    }

    fn key(code: KeyCode, ctrl: bool) -> KeyEvent {
        KeyEvent::new(
            code,
            if ctrl {
                KeyModifiers::CONTROL
            } else {
                KeyModifiers::NONE
            },
        )
    }

    #[test]
    fn debounce_then_send_once() {
        let mut ed = Editor::new(TEXT, None);
        let t0 = Instant::now();
        let Some(Request::Check { id, text }) = ed.tick(t0) else {
            panic!("initial check")
        };
        assert_eq!((id, text.as_str()), (1, TEXT));
        assert!(ed.tick(t0).is_none(), "same version not resent");
        ed.handle_key(key(KeyCode::Char('x'), false), t0).unwrap();
        assert!(
            ed.tick(t0 + Duration::from_millis(100)).is_none(),
            "still typing"
        );
        assert!(matches!(
            ed.tick(t0 + DEBOUNCE),
            Some(Request::Check { id: 2, .. })
        ));
    }

    #[test]
    fn stale_result_is_not_applied() {
        let mut ed = Editor::new(TEXT, None);
        let t0 = Instant::now();
        ed.tick(t0);
        ed.handle_key(key(KeyCode::Char('x'), false), t0).unwrap();
        checked(&mut ed, 1);
        assert!(ed.fresh().is_none());
        assert!(ed.check.is_none(), "result for an older text is dropped");
    }

    #[test]
    fn accept_fix_through_popup() {
        let mut ed = Editor::new(TEXT, None);
        let t0 = Instant::now();
        ed.tick(t0);
        checked(&mut ed, 1);
        assert_eq!(ed.list.selected(), Some(0));
        ed.handle_key(key(KeyCode::Char(' '), true), t0).unwrap();
        assert!(ed.popup);
        let r = ed.fresh().unwrap().visible[0]
            .replacements
            .iter()
            .position(|r| r.value == "This")
            .unwrap();
        let digit = char::from_digit(r as u32 + 1, 10).unwrap();
        ed.handle_key(key(KeyCode::Char(digit), false), t0).unwrap();
        assert_eq!(ed.text(), "😀 This is a tset. He go to school yesterday.");
        assert!(ed.dirty);
        assert!(ed.fresh().is_none(), "needs a re-check");
        assert!(ed.tick(t0).is_some(), "re-check is sent right away");
    }

    #[test]
    fn ctrl_n_jumps_to_next_issue() {
        let mut ed = Editor::new(TEXT, None);
        let t0 = Instant::now();
        ed.tick(t0);
        checked(&mut ed, 1);
        ed.handle_key(key(KeyCode::Char('n'), true), t0).unwrap();
        // "tset" is at UTF-16 offset 12 but char column 11: the emoji is two units, one char.
        assert_eq!(ed.cursor(), (0, 11));
    }

    #[test]
    fn ignore_rule_hides_its_matches() {
        let mut ed = Editor::new(TEXT, None);
        let t0 = Instant::now();
        ed.tick(t0);
        checked(&mut ed, 1);
        ed.handle_key(key(KeyCode::Char(' '), true), t0).unwrap();
        ed.handle_key(key(KeyCode::Char('i'), false), t0).unwrap();
        let left: Vec<String> = ed
            .fresh()
            .unwrap()
            .visible
            .iter()
            .map(|m| m.rule.as_ref().unwrap().id.clone())
            .collect();
        assert_eq!(left, vec!["HE_VERB_AGR".to_string()]);
    }

    #[test]
    fn quit_with_unsaved_changes_asks_once() {
        let mut ed = Editor::new("a", None);
        let t0 = Instant::now();
        ed.handle_key(key(KeyCode::Char('b'), false), t0).unwrap();
        assert_eq!(
            ed.handle_key(key(KeyCode::Char('q'), true), t0).unwrap(),
            Action::Continue
        );
        assert_eq!(
            ed.handle_key(key(KeyCode::Char('q'), true), t0).unwrap(),
            Action::Quit
        );
    }

    /// Start an editor on TEXT with a fresh check whose response `edit` may change first.
    fn walk_editor(edit: impl FnOnce(&mut CheckResponse)) -> (Editor<'static>, Instant) {
        let mut ed = Editor::new(TEXT, None);
        let t0 = Instant::now();
        ed.tick(t0);
        let mut r: CheckResponse = serde_json::from_str(FIXTURE).unwrap();
        edit(&mut r);
        ed.on_response(Response::Checked {
            id: 1,
            result: Ok(r),
        });
        assert!(ed.fresh().is_some());
        (ed, t0)
    }

    fn only(r: &mut CheckResponse, i: usize, value: &str) {
        r.matches[i].replacements.retain(|x| x.value == value);
        assert_eq!(r.matches[i].replacements.len(), 1);
    }

    fn walk_digit(ed: &Editor, value: &str) -> char {
        let w = ed.walk.as_ref().expect("walking");
        let r = w.matches[w.next]
            .replacements
            .iter()
            .position(|x| x.value == value)
            .unwrap();
        char::from_digit(r as u32 + 1, 10).unwrap()
    }

    #[test]
    fn walk_applies_single_suggestions_then_asks() {
        let (mut ed, t0) = walk_editor(|r| {
            only(r, 0, "This");
            only(r, 1, "test");
        });
        ed.handle_key(key(KeyCode::Char('g'), true), t0).unwrap();
        // Both single fixes landed after the emoji, shifting "go" by +1 UTF-16 unit.
        assert_eq!(ed.text(), "😀 This is a test. He go to school yesterday.");
        assert!(ed.popup && ed.walk.is_some(), "waits on 'go'");
        assert_eq!(ed.cursor(), (0, 21), "cursor on 'go'");
        let d = walk_digit(&ed, "went");
        ed.handle_key(key(KeyCode::Char(d), false), t0).unwrap();
        assert_eq!(ed.text(), "😀 This is a test. He went to school yesterday.");
        assert!(ed.walk.is_none() && !ed.popup);
        assert_eq!(
            ed.status.as_deref(),
            Some("Fixed 3 (2 automatically), skipped 0.")
        );
        assert!(ed.tick(t0).is_some(), "re-check right after the walk");
    }

    #[test]
    fn walk_sends_no_check_while_running() {
        let (mut ed, t0) = walk_editor(|_| {});
        ed.handle_key(key(KeyCode::Char('g'), true), t0).unwrap();
        let d = walk_digit(&ed, "This");
        ed.handle_key(key(KeyCode::Char(d), false), t0).unwrap();
        assert!(ed.walk.is_some());
        assert!(ed.tick(t0 + DEBOUNCE * 10).is_none());
    }

    #[test]
    fn walk_stops_on_issue_without_suggestion() {
        let (mut ed, t0) = walk_editor(|r| {
            only(r, 0, "This");
            r.matches[1].replacements.clear();
        });
        ed.handle_key(key(KeyCode::Char('g'), true), t0).unwrap();
        assert_eq!(ed.walk.as_ref().unwrap().next, 1);
        ed.handle_key(key(KeyCode::Char('1'), false), t0).unwrap();
        assert_eq!(ed.walk.as_ref().unwrap().next, 1, "nothing to choose");
        assert_eq!(ed.text(), "😀 This is a tset. He go to school yesterday.");
        ed.handle_key(key(KeyCode::Char('s'), false), t0).unwrap();
        assert_eq!(ed.walk.as_ref().unwrap().next, 2);
    }

    #[test]
    fn walk_esc_keeps_applied_fixes() {
        let (mut ed, t0) = walk_editor(|r| only(r, 0, "This"));
        ed.handle_key(key(KeyCode::Char('g'), true), t0).unwrap();
        ed.handle_key(key(KeyCode::Esc, false), t0).unwrap();
        assert!(ed.walk.is_none() && !ed.popup);
        assert_eq!(ed.text(), "😀 This is a tset. He go to school yesterday.");
        assert_eq!(
            ed.status.as_deref(),
            Some("Fixed 1 (1 automatically), skipped 0.")
        );
    }

    #[test]
    fn walk_ignore_rule_skips_later_matches_of_that_rule() {
        let (mut ed, t0) = walk_editor(|_| {});
        ed.handle_key(key(KeyCode::Char('g'), true), t0).unwrap();
        ed.handle_key(key(KeyCode::Char('i'), false), t0).unwrap();
        // tset shares Ths's rule: the walk goes straight to "go".
        assert_eq!(ed.walk.as_ref().unwrap().next, 2);
        assert_eq!(ed.text(), TEXT);
    }

    #[test]
    fn walk_ignore_rule_without_fixes_hides_the_rule_afterwards() {
        let (mut ed, t0) = walk_editor(|_| {});
        ed.handle_key(key(KeyCode::Char('g'), true), t0).unwrap();
        ed.handle_key(key(KeyCode::Char('i'), false), t0).unwrap();
        ed.handle_key(key(KeyCode::Esc, false), t0).unwrap();
        // No fix was applied, so no re-check comes: the cached list must already drop the rule.
        assert!(ed.tick(t0 + DEBOUNCE * 10).is_none());
        let left: Vec<String> = ed
            .fresh()
            .unwrap()
            .visible
            .iter()
            .map(|m| m.rule.as_ref().unwrap().id.clone())
            .collect();
        assert_eq!(left, vec!["HE_VERB_AGR".to_string()]);
    }

    #[test]
    fn walk_skips_match_overlapping_an_applied_fix() {
        let (mut ed, t0) = walk_editor(|r| {
            // A second match inside "Ths" (offset 4..6) with a single suggestion.
            let mut inner = r.matches[1].clone();
            inner.offset = 4;
            inner.length = 2;
            inner.replacements.truncate(1);
            r.matches.insert(1, inner);
        });
        ed.handle_key(key(KeyCode::Char('g'), true), t0).unwrap();
        let d = walk_digit(&ed, "This");
        ed.handle_key(key(KeyCode::Char(d), false), t0).unwrap();
        assert_eq!(ed.text(), TEXT.replacen("Ths", "This", 1));
        assert_eq!(
            ed.walk.as_ref().unwrap().next,
            2,
            "overlap skipped, waits on tset"
        );
    }

    #[test]
    fn walk_needs_a_fresh_check_and_blocks_typing() {
        let mut ed = Editor::new(TEXT, None);
        let t0 = Instant::now();
        ed.handle_key(key(KeyCode::Char('g'), true), t0).unwrap();
        assert!(ed.walk.is_none());
        assert_eq!(ed.status.as_deref(), Some("Checking…"));

        let (mut ed, t0) = walk_editor(|_| {});
        ed.handle_key(key(KeyCode::Char('g'), true), t0).unwrap();
        ed.handle_key(key(KeyCode::Char('x'), false), t0).unwrap();
        assert_eq!(ed.text(), TEXT, "typing is ignored during a walk");
    }

    /// A fresh, empty directory under the system temp dir.
    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grammar-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn create_unique_never_truncates_an_existing_file() {
        let d = temp_dir("unique");
        let (p1, _) = create_unique(&d, "grammar-x", "txt").unwrap();
        assert_eq!(p1, d.join("grammar-x.txt"));
        std::fs::write(&p1, "keep").unwrap();
        let (p2, _) = create_unique(&d, "grammar-x", "txt").unwrap();
        assert_eq!(p2, d.join("grammar-x-2.txt"));
        assert_eq!(std::fs::read_to_string(&p1).unwrap(), "keep");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn save_without_file_creates_one_and_keeps_using_it() {
        let d = temp_dir("save");
        let mut ed = Editor::new("first", None);
        ed.save_in(&d).unwrap();
        let path = ed.path.clone().expect("a file was created");
        assert_eq!(path.parent(), Some(d.as_path()));
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("grammar-") && name.ends_with(".txt"),
            "{name}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");
        assert!(ed.status.as_deref().unwrap().ends_with("(new file)."));
        assert!(!ed.dirty);

        let t0 = Instant::now();
        ed.handle_key(key(KeyCode::End, false), t0).unwrap();
        ed.handle_key(key(KeyCode::Char('!'), false), t0).unwrap();
        ed.save_in(&d).unwrap();
        assert_eq!(ed.path.as_ref(), Some(&path), "same file");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first!");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn ctrl_o_asks_to_copy_the_whole_text() {
        let mut ed = Editor::new("line one\nline two", None);
        let action = ed
            .handle_key(key(KeyCode::Char('o'), true), Instant::now())
            .unwrap();
        assert_eq!(action, Action::Copy("line one\nline two".into()));
        assert_eq!(ed.text(), "line one\nline two", "copying doesn't edit");
    }

    #[test]
    fn highlight_pattern_escapes_and_bounds_words() {
        let r: CheckResponse = serde_json::from_str(FIXTURE).unwrap();
        assert_eq!(
            highlight_pattern(TEXT, &r.matches),
            r"\bThs\b|\bgo\b|\btset\b"
        );
    }
}
