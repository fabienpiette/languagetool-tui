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
    let _ = (text, matches, decisions);
    todo!("step 2")
}

/// Set `IgnoreRule` on every match whose rule id equals that of `matches[index]`.
pub fn ignore_rule(matches: &[Match], decisions: &mut [Decision], index: usize) {
    let _ = (matches, decisions, index);
    todo!("step 2")
}
