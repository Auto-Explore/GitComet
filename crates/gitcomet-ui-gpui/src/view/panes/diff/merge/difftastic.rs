//! What Difftastic says about the changes of both sides. It decides which
//! words of a change are marked. What a change is, and how it is merged, stays
//! a matter of lines.

use super::{MergeView, Pane};
use crate::ui_runtime::background_compute;
use crate::view::conflict_resolver::document::{MergeInput, MergeInputs};
use gitcomet_core::diff_engine::{DiffEngine, DiffEngineFallback, StructuralDiffOutcome};
use gitcomet_core::services::CancellationToken;
use gitcomet_difftastic::Input;
use gpui::{Context, SharedString, Task};
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

/// The bytes that changed in the lines of a text.
type ChangedBytes = BTreeMap<usize, Vec<Range<usize>>>;

/// What changed in both of two texts, or why Difftastic cannot tell.
type Verdict = Result<[ChangedBytes; 2], DiffEngineFallback>;

#[derive(Debug)]
struct Compared {
    old: MergeInput,
    new: MergeInput,
    verdict: Verdict,
}

/// Everything Difftastic said so far about the inputs of a merge.
#[derive(Clone, Debug, Default)]
pub(super) struct StructuralChanges(Vec<Arc<Compared>>);

impl StructuralChanges {
    /// What changed in `text`, read against another input. `None` unless
    /// Difftastic compared these two.
    pub(super) fn of(&self, text: MergeInput, other: MergeInput) -> Option<&ChangedBytes> {
        self.0.iter().find_map(|compared| {
            let [old, new] = compared.verdict.as_ref().ok()?;
            if (text, other) == (compared.old, compared.new) {
                Some(old)
            } else {
                ((text, other) == (compared.new, compared.old)).then_some(new)
            }
        })
    }
}

/// Difftastic at work on a merge.
#[derive(Default)]
pub(super) struct Difftastic {
    /// The texts it compares or has compared. `None` when its marks are not
    /// wanted.
    inputs: Option<Arc<MergeInputs>>,
    pub(super) changes: StructuralChanges,
    _work: Option<Work>,
}

/// Comparisons that stop once nobody waits for them.
pub(super) struct Work {
    pub(super) cancellation: CancellationToken,
    pub(super) _task: Task<()>,
}

impl Drop for Work {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

/// Which inputs are read against each other: what each side did since the
/// base, or what sets the sides apart in a file that both of them added.
fn pairs(inputs: &MergeInputs) -> Vec<(MergeInput, MergeInput)> {
    use MergeInput::{Base, Local, Remote};
    match inputs.text(Base) {
        Some(_) => vec![(Base, Local), (Base, Remote)],
        None => vec![(Local, Remote)],
    }
}

/// `None` when nobody waits for the answer any more.
pub(super) fn compare(
    path: &Path,
    inputs: &MergeInputs,
    (old, new): (MergeInput, MergeInput),
    cancellation: &CancellationToken,
) -> Option<Verdict> {
    let text = |input| inputs.text(input).map_or("", |input| input.text().as_ref());
    let (old, new) = (text(old), text(new));
    let outcome = gitcomet_difftastic::compare(Input { path, old, new }, cancellation);
    Some(match outcome.ok()? {
        StructuralDiffOutcome::Compared(diff) => Ok([diff.old_changes, diff.new_changes]),
        StructuralDiffOutcome::Unchanged => Ok(Default::default()),
        StructuralDiffOutcome::Fallback(reason) => Err(reason),
    })
}

impl MergeView {
    /// Have Difftastic compare the texts of the merge if its marks are wanted,
    /// and forget what it said about others.
    pub(super) fn sync_difftastic(&mut self, cx: &mut Context<Self>) {
        let engine = self.display.map(|display| display.engine);
        let is_wanted = engine == Some(DiffEngine::Difftastic);
        let document = self.document.as_ref().filter(|_| is_wanted);
        let inputs = document.map(|document| Arc::clone(document.inputs()));
        if self.difftastic.inputs == inputs {
            return;
        }
        let work = inputs.clone().map(|inputs| self.compare_inputs(inputs, cx));
        self.difftastic = Difftastic {
            inputs,
            changes: StructuralChanges::default(),
            _work: work,
        };
        self.recolour_words(cx);
    }

    /// Compare one pair after the other. The words are those of the line diff
    /// until the answer is there.
    fn compare_inputs(&self, inputs: Arc<MergeInputs>, cx: &mut Context<Self>) -> Work {
        let cancellation = CancellationToken::new();
        let (token, path) = (cancellation.clone(), Arc::clone(&self.path));
        let task = cx.spawn(async move |view, cx| {
            for (old, new) in pairs(&inputs) {
                let (path, inputs, token) = (path.clone(), inputs.clone(), token.clone());
                let verdict =
                    background_compute(move || compare(&path, &inputs, (old, new), &token)).await;
                let Some(verdict) = verdict else {
                    return;
                };
                let compared = Arc::new(Compared { old, new, verdict });
                let told = view.update(cx, |view, cx| {
                    view.difftastic.changes.0.push(compared);
                    view.recolour_words(cx);
                });
                if told.is_err() {
                    return;
                }
            }
        });
        Work {
            cancellation,
            _task: task,
        }
    }

    /// Mark the changed words of every pane anew.
    pub(super) fn recolour_words(&mut self, cx: &mut Context<Self>) {
        for pane in Pane::ALL {
            self.bind_highlights(pane, cx);
        }
        cx.notify();
    }

    /// Why words are marked as in a line diff although Difftastic is chosen.
    pub(in crate::view) fn difftastic_fallback(&self) -> Option<SharedString> {
        let compared = &self.difftastic.changes.0;
        let expected = pairs(self.difftastic.inputs.as_ref()?).len();
        if compared.len() < expected {
            return None;
        }
        let failures = compared.iter().filter_map(|compared| {
            let reason = compared.verdict.as_ref().err()?;
            Some((Pane::of_input(compared.new).name(), reason.label()))
        });
        let failures: Vec<_> = failures.collect();
        let mut reasons: Vec<_> = failures.iter().map(|(_, reason)| *reason).collect();
        reasons.dedup();
        let text = match failures.as_slice() {
            [] => return None,
            [(side, reason)] if expected > 1 => format!("Line by line in {side} · {reason}"),
            _ => format!("Line by line · {}", reasons.join(" · ")),
        };
        Some(text.into())
    }
}
