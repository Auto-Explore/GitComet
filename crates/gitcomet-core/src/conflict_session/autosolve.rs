use super::{AutosolvePickSide, AutosolveRule};
use crate::merge::{MergeOptions, MergePlan, normalized_without_whitespace, render_merge_plan};

/// The merged text, when no conflict of `plan` needs a decision.
///
/// A plan already takes what only one side changed and what both sides changed
/// in the same way. Of the conflicts it leaves, those that differ only in
/// whitespace take the local side.
pub fn try_autosolve_merge_plan(plan: &MergePlan, options: &MergeOptions) -> Option<String> {
    let mut autosolved = plan.clone();
    for &index in plan.unresolved_block_indices() {
        if plan.blocks[index].whitespace_conflict {
            autosolved.replace_selection(index, plan.local_source().into());
        }
    }
    let merged = render_merge_plan(&autosolved, options);
    merged.is_clean().then_some(merged.output)
}

/// Returns `true` if `a` and `b` differ only in whitespace.
///
/// This deliberately removes every whitespace character with the same
/// normalizer used for whole-line equivalence by the alignment planner, so
/// that a block the planner classified as a whitespace conflict and a block
/// this predicate accepts are the same set.
///
/// Note this is *wider* than "the same tokens, spaced differently": deleting
/// whitespace also makes `"    return x"` and `"return x"` equal, so in an
/// indentation-sensitive language it accepts a re-indent that changes which
/// block a statement belongs to. Callers must keep it behind an explicit user
/// action — see [`AutosolveRule::WhitespaceOnly`].
pub fn is_whitespace_only_diff(a: &str, b: &str) -> bool {
    a != b && normalized_without_whitespace(a) == normalized_without_whitespace(b)
}

/// Safe auto-resolve decision helper.
///
/// Returns which side to pick when one of the always-safe rules applies.
pub fn safe_auto_resolve_pick(
    base: Option<&str>,
    ours: &str,
    theirs: &str,
    whitespace_normalize: bool,
) -> Option<(AutosolveRule, AutosolvePickSide)> {
    // Rule 1: both sides identical.
    if ours == theirs {
        return Some((AutosolveRule::IdenticalSides, AutosolvePickSide::Ours));
    }

    // Rules 2 & 3 require a base.
    if let Some(base_raw) = base {
        // Rule 2: only theirs changed (ours == base).
        if ours == base_raw && theirs != base_raw {
            return Some((AutosolveRule::OnlyTheirsChanged, AutosolvePickSide::Theirs));
        }

        // Rule 3: only ours changed (theirs == base).
        if theirs == base_raw && ours != base_raw {
            return Some((AutosolveRule::OnlyOursChanged, AutosolvePickSide::Ours));
        }
    }

    // Rule 4 (optional): whitespace-only difference between sides.
    // This rule does not require a base.
    if whitespace_normalize && is_whitespace_only_diff(ours, theirs) {
        return Some((AutosolveRule::WhitespaceOnly, AutosolvePickSide::Ours));
    }

    None
}
