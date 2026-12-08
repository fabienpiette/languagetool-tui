//! What the user decided for each match, and applying accepted fixes to the text.

use crate::api::Match;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Decision {
    #[default]
    Pending,
    /// Index into `Match::replacements`.
    Accept(usize),
    Skip,
    /// Skip this match and every other match with the same rule id.
    IgnoreRule,
}

/// Apply every `Accept` to `text` and return the new text.
///
/// `matches` carry offsets into the *original* `text` (UTF-16 units). Fixes are applied from the
/// end of the text back to the start so earlier offsets stay valid. When two accepted matches
/// overlap, the one that starts first wins and the other is dropped.
/// `decisions.len()` must equal `matches.len()`.
pub fn apply(text: &str, matches: &[Match], decisions: &[Decision]) -> String {
    debug_assert_eq!(matches.len(), decisions.len());
    let mut accepted: Vec<_> = matches
        .iter()
        .zip(decisions)
        .filter_map(|(m, decision)| {
            let Decision::Accept(index) = decision else {
                return None;
            };
            m.replacements
                .get(*index)
                .map(|replacement| (m, replacement))
        })
        .collect();
    accepted.sort_by_key(|(m, _)| m.offset);

    let mut fixes = Vec::new();
    let mut previous_end = 0;
    for (m, replacement) in accepted {
        let span = crate::offsets::span(text, m.offset, m.length);
        if span.start < previous_end {
            continue;
        }
        previous_end = span.end;
        fixes.push((span, &replacement.value));
    }
    let mut result = text.to_owned();
    for (span, value) in fixes.into_iter().rev() {
        result.replace_range(span.start..span.end, value);
    }
    result
}

/// Set `IgnoreRule` on every match whose rule id equals that of `matches[index]`.
pub fn ignore_rule(matches: &[Match], decisions: &mut [Decision], index: usize) {
    let Some(rule) = matches.get(index).and_then(|m| m.rule.as_ref()) else {
        return;
    };
    for (m, decision) in matches.iter().zip(decisions) {
        if m.rule
            .as_ref()
            .is_some_and(|candidate| candidate.id == rule.id)
        {
            *decision = Decision::IgnoreRule;
        }
    }
}
