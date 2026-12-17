//! Rendering helpers shared by the review screen and the editor.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

use crate::api::Match;
use crate::fixes::Decision;
use crate::offsets;

pub const ERROR: Style = Style::new()
    .fg(Color::Red)
    .add_modifier(Modifier::UNDERLINED);
pub const CURRENT: Style = Style::new()
    .fg(Color::Black)
    .bg(Color::Yellow)
    .add_modifier(Modifier::BOLD);
pub const ACCEPTED: Style = Style::new().fg(Color::Green).add_modifier(Modifier::BOLD);
pub const MUTED: Style = Style::new().fg(Color::DarkGray);
pub const KEY: Style = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);

/// A highlighted byte range of the text, optionally displayed as replacement text.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub start: usize,
    pub end: usize,
    pub style: Style,
    pub replace_with: Option<String>,
}

/// Marks for every match: current match highlighted, accepted ones previewed in green,
/// skipped/ignored ones left plain, pending ones underlined. Overlapping marks keep the first.
pub fn marks(
    text: &str,
    matches: &[Match],
    decisions: &[Decision],
    current: Option<usize>,
) -> Vec<Mark> {
    let mut out: Vec<Mark> = Vec::new();
    let mut order: Vec<usize> = (0..matches.len()).collect();
    order.sort_by_key(|&i| matches[i].offset);
    let mut last_end = 0;
    for i in order {
        let m = &matches[i];
        let sp = offsets::span(text, m.offset, m.length);
        if sp.start < last_end {
            continue;
        }
        let decision = decisions.get(i).copied().unwrap_or_default();
        let (style, replace_with) = match decision {
            Decision::Accept(r) => match m.replacements.get(r) {
                Some(rep) => (ACCEPTED, Some(rep.value.clone())),
                None => (ERROR, None),
            },
            Decision::Skip | Decision::IgnoreRule => (Style::new(), None),
            Decision::Pending => (ERROR, None),
        };
        let style = if current == Some(i) { CURRENT } else { style };
        out.push(Mark {
            start: sp.start,
            end: sp.end,
            style,
            replace_with,
        });
        last_end = sp.end;
    }
    out
}

/// Split `text` into styled lines according to `marks` (sorted, non-overlapping byte ranges).
pub fn styled_lines(text: &str, marks: &[Mark]) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut cur: Vec<Span<'static>> = Vec::new();
    let push =
        |s: &str, style: Style, lines: &mut Vec<Line<'static>>, cur: &mut Vec<Span<'static>>| {
            let mut parts = s.split('\n').peekable();
            while let Some(part) = parts.next() {
                if !part.is_empty() {
                    cur.push(Span::styled(part.to_string(), style));
                }
                if parts.peek().is_some() {
                    lines.push(Line::from(std::mem::take(cur)));
                }
            }
        };
    let mut pos = 0;
    for m in marks {
        if m.start < pos || m.end > text.len() {
            continue;
        }
        push(&text[pos..m.start], Style::new(), &mut lines, &mut cur);
        let shown = m.replace_with.as_deref().unwrap_or(&text[m.start..m.end]);
        // An empty span (e.g. a deletion accepted, or a zero-length match) stays visible.
        let shown = if shown.is_empty() { "∅" } else { shown };
        push(shown, m.style, &mut lines, &mut cur);
        pos = m.end;
    }
    push(&text[pos..], Style::new(), &mut lines, &mut cur);
    lines.push(Line::from(cur));
    lines
}

/// Rows the first `row` logical lines take once wrapped at `width` columns (approximate: counts
/// chars, ignores word-boundary wrapping). Used to scroll the current match into view.
pub fn wrapped_rows_before(text: &str, row: usize, width: u16) -> usize {
    let width = usize::from(width.max(1));
    text.split('\n')
        .take(row)
        .map(|l| l.chars().count().div_ceil(width).max(1))
        .sum()
}

/// The detail panel for one match: message, rule, numbered replacements.
pub fn match_panel(m: &Match, decision: Decision) -> Paragraph<'static> {
    let title = m
        .short_message
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| m.rule.as_ref().map(|r| r.category.name.clone()))
        .unwrap_or_else(|| "Issue".to_string());
    let rule = m
        .rule
        .as_ref()
        .map(|r| format!(" {} ", r.id))
        .unwrap_or_default();
    let mut lines = vec![Line::from(m.message.clone())];
    let mut reps: Vec<Span<'static>> = Vec::new();
    for (i, r) in m.replacements.iter().take(9).enumerate() {
        let style = if decision == Decision::Accept(i) {
            ACCEPTED
        } else {
            Style::new()
        };
        reps.push(Span::styled(format!("{}", i + 1), KEY));
        reps.push(Span::styled(format!(" {}  ", r.value), style));
    }
    if reps.is_empty() {
        reps.push(Span::styled("no suggestion", MUTED));
    }
    lines.push(Line::default());
    lines.push(Line::from(reps));
    let status = match decision {
        Decision::Pending => None,
        Decision::Accept(_) => Some("accepted"),
        Decision::Skip => Some("skipped"),
        Decision::IgnoreRule => Some("rule ignored"),
    };
    let mut block = Block::bordered()
        .title(format!(" {title} "))
        .title_bottom(Line::styled(rule, MUTED));
    if let Some(s) = status {
        block = block.title(Line::styled(format!(" {s} "), MUTED).right_aligned());
    }
    Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .block(block)
}

/// Footer line from (key, label) pairs.
pub fn keys_line(keys: &[(&str, &str)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (i, (k, label)) in keys.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" · ", MUTED));
        }
        spans.push(Span::styled(k.to_string(), KEY));
        spans.push(Span::raw(format!(" {label}")));
    }
    Line::from(spans)
}

/// Footer while the Ctrl-g walk waits on issue `pos` of `total`.
pub fn walk_footer(pos: usize, total: usize) -> Line<'static> {
    let mut line = keys_line(&[
        ("1-9", "choose"),
        ("s", "skip"),
        ("i", "ignore rule"),
        ("Esc", "stop"),
    ]);
    line.spans.insert(
        0,
        Span::styled(format!("Fix all {pos}/{total} · "), ACCEPTED),
    );
    line
}

/// Footer showing a finished walk's summary followed by the keys that still apply.
pub fn summary_footer(summary: &str, keys: &[(&str, &str)]) -> Line<'static> {
    let mut line = keys_line(keys);
    line.spans
        .insert(0, Span::styled(format!("{summary} · "), ACCEPTED));
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_text(l: &Line) -> String {
        l.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn styled_lines_split_on_newlines_and_preview_replacements() {
        let text = "ab\ncd ef";
        let marks = vec![Mark {
            start: 1,
            end: 5,
            style: ACCEPTED,
            replace_with: Some("X\nY".into()),
        }];
        let lines = styled_lines(text, &marks);
        let texts: Vec<String> = lines.iter().map(line_text).collect();
        assert_eq!(texts, vec!["aX", "Y ef"]);
    }

    #[test]
    fn trailing_newline_gives_empty_last_line() {
        let lines = styled_lines("a\n", &[]);
        assert_eq!(lines.len(), 2);
        assert_eq!(line_text(&lines[1]), "");
    }

    #[test]
    fn wrapped_rows_count_long_lines() {
        assert_eq!(wrapped_rows_before("aaaaa\n\nb", 2, 2), 3 + 1);
        assert_eq!(wrapped_rows_before("x", 0, 10), 0);
    }
}
