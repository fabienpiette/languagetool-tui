//! Review screen: walk through the matches of one check, accept or skip each fix.
//! Used by `grammar check FILE` and `grammar pipe`.

use anyhow::Result;
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

use crate::api::CheckResponse;
use crate::fixes::{self, Decision};
use crate::offsets;
use crate::term::Tui;
use crate::ui::widgets;

/// How the review ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Write (or print) this text: the original with accepted fixes applied.
    Apply(String),
    /// Leave everything as it was.
    Cancel,
}

#[derive(Debug, Clone)]
pub struct ReviewState {
    pub title: String,
    pub text: String,
    pub check: CheckResponse,
    pub decisions: Vec<Decision>,
    pub current: usize,
    /// Set after `q` with accepted fixes: the next `q` discards them.
    pub confirm_quit: bool,
}

impl ReviewState {
    pub fn new(title: impl Into<String>, text: String, check: CheckResponse) -> Self {
        let decisions = vec![Decision::Pending; check.matches.len()];
        Self {
            title: title.into(),
            text,
            check,
            decisions,
            current: 0,
            confirm_quit: false,
        }
    }

    pub fn accepted(&self) -> usize {
        self.decisions
            .iter()
            .filter(|d| matches!(d, Decision::Accept(_)))
            .count()
    }

    pub fn result(&self) -> String {
        fixes::apply(&self.text, &self.check.matches, &self.decisions)
    }

    /// Move to the next match still pending after the current one (wrapping), or stay put.
    fn advance(&mut self) {
        let n = self.decisions.len();
        for step in 1..=n {
            let i = (self.current + step) % n;
            if self.decisions[i] == Decision::Pending {
                self.current = i;
                return;
            }
        }
    }

    /// Apply one key press. Returns `Some` when the review is over.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Outcome> {
        if key.kind != KeyEventKind::Press {
            return None;
        }
        let quitting = std::mem::take(&mut self.confirm_quit);
        let n = self.check.matches.len();
        match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Some(Outcome::Cancel);
            }
            KeyCode::Char('q') | KeyCode::Esc => {
                if self.accepted() == 0 || quitting {
                    return Some(Outcome::Cancel);
                }
                self.confirm_quit = true;
            }
            KeyCode::Char('w') | KeyCode::Enter => return Some(Outcome::Apply(self.result())),
            _ if n == 0 => {}
            KeyCode::Char(c @ '1'..='9') => {
                let r = c as usize - '1' as usize;
                if r < self.check.matches[self.current].replacements.len() {
                    self.decisions[self.current] = Decision::Accept(r);
                    self.advance();
                }
            }
            KeyCode::Char('s') | KeyCode::Char(' ') => {
                self.decisions[self.current] = Decision::Skip;
                self.advance();
            }
            KeyCode::Char('i') => {
                fixes::ignore_rule(&self.check.matches, &mut self.decisions, self.current);
                self.advance();
            }
            KeyCode::Char('u') | KeyCode::Backspace => {
                self.decisions[self.current] = Decision::Pending
            }
            KeyCode::Char('n')
            | KeyCode::Right
            | KeyCode::Down
            | KeyCode::Tab
            | KeyCode::Char('j') => {
                self.current = (self.current + 1) % n;
            }
            KeyCode::Char('p')
            | KeyCode::Left
            | KeyCode::Up
            | KeyCode::BackTab
            | KeyCode::Char('k') => {
                self.current = (self.current + n - 1) % n;
            }
            _ => {}
        }
        None
    }

    pub fn render(&self, frame: &mut Frame) {
        let [header, body, detail, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(6),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        // Header: title, language, position, counters, warnings.
        let lang = &self.check.language;
        let lang = match &lang.detected_language {
            Some(d) if d.code != lang.code => format!("{} (detected {})", lang.code, d.code),
            _ => lang.code.clone(),
        };
        let n = self.check.matches.len();
        let pos = if n == 0 {
            "no issues".to_string()
        } else {
            format!("{}/{n}", self.current + 1)
        };
        let mut head = vec![
            Span::styled(
                format!(" {} ", self.title),
                Style::new().fg(Color::Black).bg(Color::Cyan),
            ),
            Span::raw(format!(" {lang} · {pos} · {} accepted", self.accepted())),
        ];
        if self
            .check
            .warnings
            .as_ref()
            .is_some_and(|w| w.incomplete_results)
        {
            head.push(Span::styled(
                "  ⚠ incomplete results (text too long?)",
                Style::new().fg(Color::Yellow),
            ));
        }
        frame.render_widget(Line::from(head), header);

        // Body: the text with marks, scrolled so the current match is visible.
        let current = (n > 0).then_some(self.current);
        let marks = widgets::marks(&self.text, &self.check.matches, &self.decisions, current);
        let inner_width = body.width.saturating_sub(2);
        let scroll = current
            .map(|i| {
                let m = &self.check.matches[i];
                let (row, _) = offsets::row_col(
                    &self.text,
                    offsets::span(&self.text, m.offset, m.length).start,
                );
                let rows = widgets::wrapped_rows_before(&self.text, row, inner_width);
                rows.saturating_sub(usize::from(body.height) / 3)
            })
            .unwrap_or(0);
        let para = Paragraph::new(widgets::styled_lines(&self.text, &marks))
            .wrap(Wrap { trim: false })
            .scroll((u16::try_from(scroll).unwrap_or(u16::MAX), 0))
            .block(Block::bordered());
        frame.render_widget(para, body);

        // Detail panel.
        if let Some(i) = current {
            frame.render_widget(
                widgets::match_panel(&self.check.matches[i], self.decisions[i]),
                detail,
            );
        } else {
            frame.render_widget(
                Paragraph::new("No issues found. Press q to quit.").block(Block::bordered()),
                detail,
            );
        }

        let keys: &[(&str, &str)] = if self.confirm_quit {
            &[
                ("q", "discard accepted fixes and quit"),
                ("any key", "keep reviewing"),
            ]
        } else {
            &[
                ("1-9", "accept"),
                ("s", "skip"),
                ("i", "ignore rule"),
                ("u", "undo"),
                ("n/p", "next/prev"),
                ("w", "apply"),
                ("q", "quit"),
            ]
        };
        frame.render_widget(widgets::keys_line(keys), footer);
    }
}

/// Run the review loop until the user applies or cancels.
pub fn run(tui: &mut Tui, mut state: ReviewState) -> Result<Outcome> {
    loop {
        tui.draw(|f| state.render(f))?;
        if let Event::Key(key) = event::read()?
            && let Some(outcome) = state.handle_key(key)
        {
            return Ok(outcome);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    const FIXTURE: &str = include_str!("../../tests/fixtures/check_emoji.json");
    const TEXT: &str = "😀 Ths is a tset. He go to school yesterday.";

    fn state() -> ReviewState {
        let check: CheckResponse = serde_json::from_str(FIXTURE).unwrap();
        ReviewState::new("test", TEXT.to_string(), check)
    }

    fn press(s: &mut ReviewState, code: KeyCode) -> Option<Outcome> {
        s.handle_key(KeyEvent::from(code))
    }

    fn rep_index(s: &ReviewState, i: usize, value: &str) -> char {
        let r = s.check.matches[i]
            .replacements
            .iter()
            .position(|r| r.value == value)
            .unwrap();
        char::from_digit(r as u32 + 1, 10).unwrap()
    }

    #[test]
    fn accept_skip_and_apply() {
        let mut s = state();
        let k = rep_index(&s, 0, "This");
        assert_eq!(press(&mut s, KeyCode::Char(k)), None);
        assert_eq!(s.current, 1);
        let k = rep_index(&s, 1, "test");
        press(&mut s, KeyCode::Char(k));
        press(&mut s, KeyCode::Char('s'));
        let out = press(&mut s, KeyCode::Char('w'));
        assert_eq!(
            out,
            Some(Outcome::Apply(
                "😀 This is a test. He go to school yesterday.".into()
            ))
        );
    }

    #[test]
    fn quit_with_accepted_fixes_asks_once() {
        let mut s = state();
        let k = rep_index(&s, 0, "This");
        press(&mut s, KeyCode::Char(k));
        assert_eq!(press(&mut s, KeyCode::Char('q')), None);
        assert!(s.confirm_quit);
        assert_eq!(press(&mut s, KeyCode::Char('q')), Some(Outcome::Cancel));
    }

    #[test]
    fn other_key_cancels_quit_confirmation() {
        let mut s = state();
        let k = rep_index(&s, 0, "This");
        press(&mut s, KeyCode::Char(k));
        press(&mut s, KeyCode::Char('q'));
        press(&mut s, KeyCode::Char('n'));
        assert!(!s.confirm_quit);
        assert_eq!(press(&mut s, KeyCode::Char('q')), None);
    }

    #[test]
    fn digit_without_such_replacement_is_ignored() {
        let mut s = state();
        s.check.matches[0].replacements.truncate(1);
        press(&mut s, KeyCode::Char('5'));
        assert_eq!(s.decisions[0], Decision::Pending);
        assert_eq!(s.current, 0);
    }

    #[test]
    fn renders_text_and_detail() {
        let s = state();
        let mut term = Terminal::new(TestBackend::new(70, 14)).unwrap();
        term.draw(|f| s.render(f)).unwrap();
        let screen: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("1/3"), "{screen}");
        assert!(screen.contains("Possible spelling mistake"), "{screen}");
        assert!(screen.contains("MORFOLOGIK_RULE_EN_US"), "{screen}");
    }
}
