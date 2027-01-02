//! Merges and edits made up at random. Every failure names a seed that fails
//! again.

use super::*;
use gitcomet_core::conflict_session::{ParsedConflictSegmentRanges, parse_conflict_marker_ranges};
use gitcomet_core::merge::ManualAlignmentList;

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

    /// Some lines of a text that has `count`.
    fn lines(&mut self, count: usize) -> Range<usize> {
        let start = self.below(count);
        start..(start + 1 + self.below(3)).min(count)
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
    use gitcomet_core::merge::{MergePlan, MergeSource, OrderedSelection};

    // The lines of every input that the conflicts of a plan have.
    let conflicts_of = |plan: &MergePlan| {
        let mut lines = [0; 3];
        let mut conflicts = Vec::new();
        for (index, block) in plan.blocks.iter().enumerate() {
            let above = lines;
            for row in &plan.rows[block.rows.clone()] {
                for (count, line) in lines.iter_mut().zip([row.a, row.b, row.c]) {
                    *count += usize::from(line.is_some());
                }
            }
            if block.original_conflict {
                conflicts.push((index, [0, 1, 2].map(|input| above[input]..lines[input])));
            }
        }
        conflicts
    };
    let options = MergeOptions::default();
    let mut compared = 0;
    for seed in 0..4_000 {
        let mut rng = Rng::new(seed);
        let (base, local, remote) = rng.merge();
        let mut plan =
            build_merge_plan_with_optional_base(base.as_deref(), &local, &remote, &options);
        let mut editing = Editing::from(MergeDocument::from_plan(&plan, plan.line_ending));
        let conflicts = conflicts_of(&plan);
        let changes = editing.document.changes().iter().enumerate();
        let own: Vec<_> = changes
            .filter(|(_, change)| change.is_conflict())
            .map(|(index, change)| {
                let sides = [change.local.clone(), change.remote.clone()];
                let [local, remote] = sides;
                let lines = match base {
                    Some(_) => [change.base.clone(), local, remote],
                    None => [local, remote, 0..0],
                };
                (index, lines)
            })
            .collect();
        // The document joins some conflicts with the changes beside them.
        if !own
            .iter()
            .map(|(_, lines)| lines)
            .eq(conflicts.iter().map(|(_, lines)| lines))
        {
            continue;
        }
        compared += 1;
        for ((index, _), (block, _)) in own.iter().zip(&conflicts) {
            let [local, remote] = [plan.local_source(), plan.remote_source()];
            let (action, sources) = match rng.below(5) {
                0 => (MergeAction::TakeOnly(LOCAL), vec![local]),
                1 => (MergeAction::TakeOnly(REMOTE), vec![remote]),
                2 => (MergeAction::TakeBoth { first: LOCAL }, vec![local, remote]),
                3 => (MergeAction::TakeBoth { first: REMOTE }, vec![remote, local]),
                _ if base.is_some() => (MergeAction::TakeBase, vec![MergeSource::A]),
                _ => (MergeAction::TakeOnly(LOCAL), vec![local]),
            };
            editing.act(*index, action);
            plan.replace_selection(*block, OrderedSelection::from_sources(sources));
        }
        assert_eq!(
            editing.text(),
            render_merge_plan(&plan, &options).output,
            "seed {seed}"
        );
        assert_eq!(editing.document.open_conflict_count(), 0, "seed {seed}");
    }
    assert!(compared > 2_000, "{compared}");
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
            at_once.put(edit);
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
        for step in 0..12 {
            let count = editing.document.changes().len();
            if count > 0 && rng.one_in(3) {
                let index = rng.below(count);
                if rng.one_in(4) {
                    split_somewhere(&mut editing, index, &mut rng);
                } else {
                    editing.act(index, rng.action());
                }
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
            let open = editing.document.open_conflict_count();
            editing.type_at(start..end.max(start), &typed);
            if end <= start {
                let decided = open - editing.document.open_conflict_count();
                assert!(decided <= 1, "seed {seed}, step {step}");
            }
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
        check_changes(&adopted.document, seed);
        assert_eq!(adopted.with_markers(), saved, "seed {seed}");
        assert_eq!(
            adopted.document.open_conflict_count(),
            editing.document.open_conflict_count(),
            "seed {seed}"
        );
        // The merge that wrote it knows more.
        let (document, fresh) = &editing.fresh;
        let adopted = document.adopt_from(Some(&editing.document), fresh, &saved);
        let adopted = Editing::from(adopted);
        // The line above markers always ends.
        let [now, before] = [&adopted, &editing].map(Editing::text);
        assert_eq!(now.trim_end(), before.trim_end(), "seed {seed}");
        let sides = [&adopted, &editing].map(|editing| {
            let open = 0..editing.document.open_conflict_count();
            open.map(|nth| editing.sides(editing.document.open_conflict(nth).unwrap()))
                .collect::<Vec<_>>()
        });
        assert_eq!(sides[0], sides[1], "seed {seed}");
    }
}

fn split_somewhere(editing: &mut Editing, index: usize, rng: &mut Rng) {
    let input = MergeInput::ALL[rng.below(3)];
    let own = editing.document.change(index).unwrap().lines(input);
    let lines = rng.lines(own.len());
    editing.split(index, input, own.start + lines.start..own.start + lines.end);
}

fn join_some(editing: &mut Editing, first: usize, rng: &mut Rng) {
    let count = editing.document.changes().len();
    let end = (first + 2 + rng.below(2)).min(count);
    editing.join(first..end);
}

/// Tools compare lines in other ways, so what they mark can be more or less
/// than a conflict of this merge.
#[test]
fn conflicts_marked_by_another_tool_open_undecided() {
    let mut wrong = Vec::new();
    for seed in 0..4_000 {
        let mut rng = Rng::new(seed);
        let mut other = editing(&mut rng);
        for _ in 0..rng.below(4) {
            let count = other.document.changes().len();
            let index = rng.below(count);
            match rng.below(2) {
                0 if count > 0 => split_somewhere(&mut other, index, &mut rng),
                1 if count > 0 => join_some(&mut other, index, &mut rng),
                _ => {}
            }
        }
        let mut file = other.with_markers();
        let places = places_outside_of_marks(&file);
        let typed = if rng.one_in(2) && !places.is_empty() {
            file.insert_str(places[rng.below(places.len())], "typed\n");
            "typed\n"
        } else {
            ""
        };
        let adopted = other.adopt(&file);
        check_changes(&adopted.document, seed);
        let is_side = |side: MergeSide| {
            let text = adopted.text_for(side, 0..adopted.document.changes().len());
            let own = other.document.inputs().side(side).text();
            text.replacen(typed, "", 1).trim_end() == own.trim_end()
        };
        if adopted.text().contains("<<<<<<<") || !MergeSide::ALL.into_iter().all(is_side) {
            wrong.push(seed);
        }
    }
    // Lines that repeat this often fit to several places.
    assert!(wrong.len() <= 1, "seeds {wrong:?}");
}

/// What another comparison takes for one conflict can be several of this merge,
/// or only a part of one.
#[test]
fn half_decided_conflicts_stay_as_they_were_marked() {
    let (mut wrong, mut found) = (Vec::new(), 0);
    for seed in 0..4_000 {
        let mut rng = Rng::new(seed);
        let mut other = editing(&mut rng);
        for _ in 0..rng.below(4) {
            let count = other.document.changes().len();
            let index = rng.below(count);
            match rng.below(2) {
                0 if count > 0 => split_somewhere(&mut other, index, &mut rng),
                1 if count > 0 => join_some(&mut other, index, &mut rng),
                _ => {}
            }
        }
        let count = other.document.open_conflict_count();
        let begun = rng.below(count);
        let Some(begun) = other.document.open_conflict(begun) else {
            continue;
        };
        let side = MergeSide::ALL[rng.below(2)];
        let action = [MergeAction::Take(side), MergeAction::Ignore(side)][rng.below(2)].clone();
        other.act(begun, action);
        found += 1;

        let (document, fresh) = &other.fresh;
        let adopted = document.adopt_from(Some(&other.document), fresh, &other.with_markers());
        let (document, text, marked) = adopted;
        let now = marked.change(&other.document, &document, begun);
        let mut adopted = Editing::from((document, text));
        check_changes(&adopted.document, seed);
        // A line that both sides removed can be a change of its own now, so the
        // text is only the same once it is decided.
        let is_same = now.is_some_and(|now| {
            let is_begun = adopted.sides(now) == other.sides(begun);
            for (editing, index) in [(&mut other, begun), (&mut adopted, now)] {
                for side in MergeSide::ALL {
                    editing.act(index, MergeAction::Take(side));
                }
            }
            is_begun && adopted.change_text(now).trim_end() == other.change_text(begun).trim_end()
        });
        if !is_same {
            wrong.push(seed);
        }
    }
    assert!(found > 1_000, "{found}");
    // Lines that repeat this often fit to several places.
    assert!(wrong.len() <= 1, "seeds {wrong:?}");
}

/// Decide, type, split and join a few times.
fn edit(editing: &mut Editing, rng: &mut Rng) {
    for _ in 0..rng.below(10) {
        let count = editing.document.changes().len();
        let index = rng.below(count);
        match rng.below(4) {
            0 if count > 0 => split_somewhere(editing, index, rng),
            1 if count > 0 => join_some(editing, index, rng),
            2 if count > 0 => {
                let action = rng.action();
                editing.act(index, action);
            }
            _ => {
                let end = editing.result.len();
                let offset = editing.result.clip_offset(rng.below(end + 1), Bias::Left);
                let typed = ["typed", "\n", "typed\n"][rng.below(3)];
                editing.type_at(offset..offset, typed);
            }
        }
    }
}

/// The inputs are the same between the changes, and those are in order.
fn check_changes(document: &MergeDocument, seed: u64) {
    let inputs = document.inputs();
    let end = MergeInput::ALL.map(|input| inputs.text(input).map_or(0, InputText::line_count));
    let mut above = [0; 3];
    let ends = document.changes().iter().map(|change| {
        let of = |input| change.lines(input);
        (
            MergeInput::ALL.map(|input| of(input).start),
            MergeInput::ALL.map(|input| of(input).end),
        )
    });
    for (start, next) in ends.chain([(end, end)]) {
        let unchanged = MergeInput::ALL.map(|input| {
            let lines = above[input as usize]..start[input as usize];
            assert!(lines.start <= lines.end, "seed {seed}");
            let text = inputs.text(input);
            text.map(|text| text.slice(&lines).lines().collect::<Vec<_>>())
        });
        let [base, local, remote] = unchanged;
        assert_eq!(local, remote, "seed {seed}");
        assert!(base.is_none() || base == local, "seed {seed}");
        above = next;
    }
}

/// A merge with longer unchanged parts between its changes.
fn long_merge(rng: &mut Rng) -> Editing {
    let mut texts = [String::new(), String::new(), String::new()];
    for _ in 0..1 + rng.below(3) {
        let base = rng.text();
        let (local, remote) = (rng.changed(&base), rng.changed(&base));
        let lines: String = (0..rng.below(30)).map(|_| rng.line() + "\n").collect();
        for (text, own) in texts.iter_mut().zip([base, local, remote]) {
            text.push_str(&own);
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&lines);
        }
    }
    let [base, local, remote] = texts;
    let base = (!rng.one_in(5)).then_some(base);
    Editing::with_base(base.as_deref(), &local, &remote)
}

/// Where an editor would move a line when `old` lines of its text become `new`
/// ones, unless the line is among them.
fn moved(line: usize, old: &Range<usize>, new: &Range<usize>) -> Option<usize> {
    if line < old.start {
        Some(line)
    } else {
        (line >= old.end).then(|| line - old.end + new.end)
    }
}

#[test]
fn folds_hide_the_same_unchanged_lines_everywhere() {
    let mut found = 0;
    for seed in 0..2_000 {
        let mut rng = Rng::new(seed);
        let mut editing = long_merge(&mut rng);
        let mut folds = Folds::default();
        // Where the lines of every fold went, if they are untouched.
        let mut places: Vec<Option<usize>> = Vec::new();
        for _ in 0..8 {
            let lines = |document: &MergeDocument, result: &Rope| {
                let own = ResultLines::of(document, result);
                (own, lines_of(0..result.len(), result).end)
            };
            let (own, end) = lines(&editing.document, &editing.result);
            folds.update(&editing.document, &editing.result, &own, |index| {
                places.get(index).copied().flatten()
            });
            let document = &editing.document;
            let mut above = 0;
            for fold in folds.iter() {
                let lines = fold.lines(document, None);
                assert!(lines.start >= above && lines.end <= end, "seed {seed}");
                above = lines.end;
                let next = fold.changes_above();
                let is_beside =
                    |index: usize| own.get(index).is_none_or(|own| lines.end + 3 <= own.start);
                assert!(is_beside(next), "seed {seed}");
                assert!(
                    next == 0 || own[next - 1].end + 3 <= lines.start,
                    "seed {seed}"
                );
                let hidden = |text: &str, lines: Range<usize>| {
                    let lines = text.lines().skip(lines.start).take(lines.len());
                    lines.map(str::to_string).collect::<Vec<_>>()
                };
                let expected = hidden(&editing.text(), lines);
                assert_eq!(expected.len(), fold.len(), "seed {seed}");
                for input in MergeInput::ALL {
                    if let Some(text) = document.inputs().text(input) {
                        let own = hidden(text.text(), fold.lines(document, Some(input)));
                        assert_eq!(own, expected, "seed {seed}");
                    }
                }
                found += 1;
            }

            let first = |fold: &Fold| fold.lines(&editing.document, None);
            let before: Vec<_> = folds.iter().map(first).collect();
            places = before.iter().map(|lines| Some(lines.start)).collect();
            if rng.one_in(3) && !folds.is_empty() {
                let index = rng.below(folds.len());
                match rng.below(3) {
                    0 => folds.open(index),
                    1 => folds.open_edge(index, FoldEdge::Top),
                    _ => {
                        let line = before[index].start + rng.below(before[index].len());
                        assert!(folds.open_line(&editing.document, None, line));
                    }
                }
            } else if rng.one_in(2) && !editing.document.changes().is_empty() {
                let index = rng.below(editing.document.changes().len());
                let action = rng.action();
                editing.act(index, action);
                places.clear();
            } else {
                let row = rng.below(editing.result.line_count() as usize);
                let at = editing.result.line_range(row as u32).end;
                let typed = ["typed", "\n", "typed\n"][rng.below(3)];
                editing.type_at(at..at, typed);
                let old = row..row + 1;
                let new = old.start..old.end + typed.matches('\n').count();
                places = before
                    .iter()
                    .map(|lines| {
                        let is_untouched = !lines.contains(&old.start);
                        moved(lines.start, &old, &new).filter(|_| is_untouched)
                    })
                    .collect();
            }
        }
    }
    assert!(found > 10_000, "{found} folds");
}

#[test]
fn split_and_joined_changes_fit_their_text() {
    for seed in 0..4_000 {
        let mut rng = Rng::new(seed);
        let mut editing = editing(&mut rng);
        edit(&mut editing, &mut rng);
        check_changes(&editing.document, seed);
    }
}

/// An alignment of lines chosen at random, if they can be beside each other.
fn alignment(document: &MergeDocument, rng: &mut Rng) -> Option<ManualAlignmentList> {
    let mut marked = MergeInput::ALL.map(|input| {
        let count = document.inputs().text(input)?.line_count();
        (count > 0).then(|| rng.lines(count))
    });
    if rng.one_in(2) {
        marked[rng.below(3)] = None;
    }
    let mut alignments = ManualAlignmentList::new();
    let alignment = document.alignment_of(&marked);
    alignments.insert(alignment).then_some(alignments)
}

#[test]
fn a_new_comparison_is_taken_over_as_a_whole() {
    for seed in 0..4_000 {
        let mut rng = Rng::new(seed);
        let editing = editing(&mut rng);
        let Some(alignments) = alignment(&editing.document, &mut rng) else {
            continue;
        };
        let (other, fresh) = editing.document.compared_with(alignments).unwrap();
        let aligned = editing
            .document
            .with_changes_of(&other, &fresh, &editing.result);
        let aligned = Editing::from(aligned);
        assert_eq!(aligned.text(), fresh, "seed {seed}");
        assert_eq!(aligned.document.changes(), other.changes(), "seed {seed}");
        let decisions = |document: &MergeDocument| {
            let count = document.changes().len();
            (0..count)
                .map(|index| document.decision(index))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            decisions(&aligned.document),
            decisions(&other),
            "seed {seed}"
        );
    }
}

#[test]
fn a_new_comparison_keeps_what_was_done_elsewhere() {
    // In the last two, changes that were split and joined pair other lines than
    // the comparison did.
    for seed in (0..4_000).chain([4_396, 5_244]) {
        let mut rng = Rng::new(seed);
        let mut editing = editing(&mut rng);
        edit(&mut editing, &mut rng);
        let Some(alignments) = alignment(&editing.document, &mut rng) else {
            continue;
        };
        let (other, fresh) = editing.document.compared_with(alignments).unwrap();
        let aligned = editing
            .document
            .with_changes_of(&other, &fresh, &editing.result);
        let aligned = Editing::from(aligned);
        check_changes(&aligned.document, seed);
        let of = |editing: &Editing| {
            let changes = editing.document.changes().iter().enumerate();
            changes
                .map(|(index, change)| {
                    let decision = editing.document.decision(index).unwrap();
                    (change.clone(), (decision, editing.change_text(index)))
                })
                .collect::<Vec<_>>()
        };
        let (before, after) = (of(&editing), of(&aligned));
        let started = editing.document.compared();
        for (change, now) in &after {
            let own = before.iter().find(|(own, _)| own == change);
            let is_new = other.changes().contains(change) && !started.contains(change);
            match own {
                Some((_, was)) if !is_new => assert_eq!(was, now, "seed {seed}: {change:?}"),
                // It was split or joined before, or was not there.
                _ => assert!(other.changes().contains(change), "seed {seed}: {change:?}"),
            }
        }
    }
}

#[test]
fn marker_lines_follow_every_edit() {
    let line = |rng: &mut Rng| {
        let marker = ["<", "=", ">"][rng.below(3)];
        match rng.below(6) {
            0 => rng.line(),
            1 => format!("{} label", marker.repeat(3 + rng.below(7))),
            _ => marker.repeat([3, 7, 7, 9][rng.below(4)]),
        }
    };
    let (mut found, mut lost) = (0, 0);
    for seed in 0..2_000 {
        let mut rng = Rng::new(seed);
        let size = MarkerSize::from_attribute(["3", "7", "9"][rng.below(3)]);
        let text = |rng: &mut Rng, most: usize| {
            let lines = rng.below(most);
            let lines = (0..lines).map(|_| line(rng)).collect::<Vec<_>>();
            rng.join(lines)
        };
        let mut result = Rope::from_text(&text(&mut rng, 40));
        let mut lines = MarkerLines::of(&result, size);
        for _ in 0..12 {
            let bias = Bias::Left;
            let start = result.clip_offset(rng.below(result.len() + 1), bias);
            let most = if rng.one_in(4) { result.len() } else { 9 };
            let end = result.clip_offset(start + rng.below(most + 1), bias);
            let typed = match rng.below(4) {
                0 => String::new(),
                1 => "\n".to_string(),
                2 => ["<", "=", ">"][rng.below(3)].to_string(),
                _ => text(&mut rng, 6),
            };
            let before = lines.mark_a_conflict();
            result.replace(start..end.max(start), &typed);
            lines.note_edit(start..end.max(start), typed.len(), &result);
            assert_eq!(lines, MarkerLines::of(&result, size), "{seed}");

            let text = result.text_for_range(0..result.len());
            let segments = parse_conflict_marker_ranges(&text, size);
            let mut segments = segments.iter();
            let is_marked =
                segments.any(|segment| matches!(segment, ParsedConflictSegmentRanges::Conflict(_)));
            assert_eq!(lines.mark_a_conflict(), is_marked, "{seed}: {text:?}");
            found += usize::from(is_marked && !before);
            lost += usize::from(before && !is_marked);
        }
    }
    assert!(found > 100 && lost > 100, "{found} {lost}");
}
