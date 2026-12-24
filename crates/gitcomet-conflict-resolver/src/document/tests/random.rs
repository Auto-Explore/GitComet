//! Merges and edits made up at random. Every failure names a seed that fails
//! again.

use super::*;

struct Rng(u64);

impl Rng {
    /// Seeds in a row give unrelated numbers.
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % limit.max(1)
    }

    fn one_in(&mut self, chances: usize) -> bool {
        self.below(chances) == 0
    }

    /// Few different lines, so that many repeat.
    fn line(&mut self) -> String {
        ["{", "}", "", "x", "y", "é", "same", "other"][self.below(8)].to_string()
    }

    fn text(&mut self) -> String {
        let lines = self.below(24);
        let lines = (0..lines).map(|_| self.line()).collect();
        self.join(lines)
    }

    fn join(&mut self, lines: Vec<String>) -> String {
        let mut text = lines.join("\n");
        if !text.is_empty() && !self.one_in(4) {
            text.push('\n');
        }
        text
    }

    fn changed(&mut self, text: &str) -> String {
        let mut lines = Vec::new();
        for line in text.lines() {
            match self.below(12) {
                0 => {}
                1 => lines.push(self.line()),
                2 => lines.extend([self.line(), line.to_string()]),
                _ => lines.push(line.to_string()),
            }
        }
        self.join(lines)
    }

    fn merge(&mut self) -> (Option<String>, String, String) {
        let base = self.text();
        let local = self.changed(&base);
        let remote = self.changed(&base);
        ((!self.one_in(5)).then_some(base), local, remote)
    }

    fn action(&mut self) -> MergeAction {
        let side = MergeSide::ALL[self.below(2)];
        match self.below(8) {
            0 | 1 => MergeAction::Take(side),
            2 => MergeAction::TakeOnly(side),
            3 => MergeAction::TakeBoth { first: side },
            4 => MergeAction::TakeBase,
            5 => MergeAction::Ignore(side),
            6 => MergeAction::Undo(side),
            _ => MergeAction::Write {
                text: self.text(),
                rule: None,
            },
        }
    }
}

fn editing(rng: &mut Rng) -> Editing {
    let (base, local, remote) = rng.merge();
    Editing::with_base(base.as_deref(), &local, &remote)
}

#[test]
fn a_decided_merge_is_what_the_plan_renders() {
    use gitcomet_core::merge::{MergeSource, OrderedSelection};

    let options = MergeOptions::default();
    for seed in 0..4_000 {
        let mut rng = Rng::new(seed);
        let (base, local, remote) = rng.merge();
        let mut plan =
            build_merge_plan_with_optional_base(base.as_deref(), &local, &remote, &options);
        let sources = if base.is_some() {
            vec![MergeSource::A, MergeSource::B, MergeSource::C]
        } else {
            vec![MergeSource::A, MergeSource::B]
        };
        for block in plan.unresolved_blocks.clone() {
            let chosen = (0..1 + rng.below(2)).map(|_| sources[rng.below(sources.len())]);
            plan.replace_selection(
                block,
                OrderedSelection::from_sources(chosen.collect::<Vec<_>>()),
            );
        }
        let rules = FxHashMap::default();
        let editing = Editing::from(MergeDocument::from_plan(&plan, &rules, plan.line_ending));
        assert_eq!(
            editing.text(),
            render_merge_plan(&plan, &options).output,
            "seed {seed}"
        );
        assert_eq!(editing.document.open_conflict_count(), 0, "seed {seed}");
    }
}

#[test]
fn decisions_in_any_order_give_the_same_text() {
    for seed in 0..4_000 {
        let mut rng = Rng::new(seed);
        let mut editing = editing(&mut rng);
        let count = editing.document.changes().len();
        if count == 0 {
            continue;
        }
        for _ in 0..12 {
            let action = rng.action();
            let index = rng.below(count);
            editing.act(index, action);
        }
        // The same decisions, made all at once on a new document.
        let mut at_once = editing.restart();
        let actions = (0..count).map(|index| {
            let decision = editing.document.decision(index).unwrap();
            let mut sides = decision.applied();
            let action = match (decision.edited, sides.next(), sides.next()) {
                (true, ..) => MergeAction::Write {
                    text: editing.change_text(index),
                    rule: None,
                },
                (_, Some(first), Some(_)) => MergeAction::TakeBoth { first },
                (_, Some(side), None) => MergeAction::TakeOnly(side),
                _ => MergeAction::TakeBase,
            };
            (index, action)
        });
        let actions: Vec<_> = actions.collect();
        if let Some(edit) = at_once.document.decide_all(actions, &at_once.result) {
            at_once.result.replace(edit.range, &edit.text);
        }
        at_once.check();
        assert_eq!(at_once.text(), editing.text(), "seed {seed}");
    }
}

#[test]
fn typing_only_changes_what_it_touches() {
    for seed in 0..4_000 {
        let mut rng = Rng::new(seed);
        let mut editing = editing(&mut rng);
        let count = editing.document.changes().len();
        for step in 0..12 {
            if count > 0 && rng.one_in(3) {
                let action = rng.action();
                let index = rng.below(count);
                editing.act(index, action);
                continue;
            }
            let len = editing.result.len();
            let boundary = |offset| editing.result.clip_offset(offset, Bias::Left);
            let start = boundary(rng.below(len + 1));
            let end = if rng.one_in(2) {
                start
            } else {
                boundary((start + rng.below(12)).min(len))
            };
            let typed = match rng.below(4) {
                0 => rng.text(),
                1 => "\n".to_string(),
                2 => "typed".to_string(),
                _ => String::new(),
            };
            let before: Vec<_> = (0..count)
                .map(|index| {
                    let range = editing.document.result_range(index).unwrap();
                    (range, editing.change_text(index))
                })
                .collect();
            editing.type_at(start..end.max(start), &typed);
            for (index, (range, text)) in before.into_iter().enumerate() {
                if range.end < start || range.start > end {
                    assert_eq!(editing.change_text(index), text, "seed {seed}, step {step}");
                }
                // Whatever is not typed over still starts on its own line.
                let range = editing.document.result_range(index).unwrap();
                let decision = editing.document.decision(index).unwrap();
                if !decision.edited && !range.is_empty() {
                    let column = editing.result.offset_to_point(range.start).column;
                    assert_eq!(column, 0, "seed {seed}, step {step}");
                }
            }
        }
    }
}

#[test]
fn a_saved_file_opens_as_it_was() {
    for seed in 0..4_000 {
        let mut rng = Rng::new(seed);
        let mut editing = editing(&mut rng);
        let count = editing.document.changes().len();
        for _ in 0..rng.below(8) {
            if count > 0 {
                let action = rng.action();
                editing.act(rng.below(count), action);
            }
            let end = editing.result.len();
            let offset = editing.result.clip_offset(rng.below(end + 1), Bias::Left);
            if rng.one_in(3) {
                editing.type_at(offset..offset, "typed");
            }
        }
        let saved = editing.with_markers();
        let adopted = editing.adopt(&saved);
        assert_eq!(adopted.with_markers(), saved, "seed {seed}");
        assert_eq!(
            adopted.document.open_conflict_count(),
            editing.document.open_conflict_count(),
            "seed {seed}"
        );
    }
}
