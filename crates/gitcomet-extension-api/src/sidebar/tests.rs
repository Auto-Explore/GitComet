use super::*;

const WORKTREE: &str = "/work/linked";

fn texts(spans: &[SidebarSpan]) -> Vec<&str> {
    spans
        .iter()
        .map(|span| match span {
            SidebarSpan::Text { text, .. } => text.as_ref(),
            _ => "",
        })
        .collect()
}

fn worktree() -> BuiltinRowKey {
    BuiltinRowKey::Worktree(WORKTREE.into())
}

fn feature() -> BranchRowKey {
    BranchRowKey::Local("feature".into())
}

fn decorated(label: &str) -> SidebarOverrides {
    SidebarOverrides::new()
        .with_row(
            worktree(),
            SidebarRowOverride::Decorate(
                SidebarRowPatch::new()
                    .with_trailing(SidebarSpan::text(label, SidebarTone::Accent))
                    .with_detail(
                        SidebarLine::new().with(SidebarSpan::text(label, SidebarTone::Secondary)),
                    )
                    .with_tooltip(label),
            ),
        )
        .with_branch(
            feature(),
            BranchRowOverride::Decorate(
                BranchRowPatch::new()
                    .with_trailing(SidebarSpan::text(label, SidebarTone::Accent))
                    .with_tooltip(label),
            ),
        )
}

fn row_patch(overrides: &SidebarOverrides) -> &SidebarRowPatch {
    match overrides.rows.get(&worktree()) {
        Some(SidebarRowOverride::Decorate(patch)) => patch,
        _ => panic!("the worktree row stays decorated"),
    }
}

fn branch_patch(overrides: &SidebarOverrides) -> &BranchRowPatch {
    match overrides.branches.get(&feature()) {
        Some(BranchRowOverride::Decorate(patch)) => patch,
        _ => panic!("the branch row stays decorated"),
    }
}

#[test]
fn two_decorations_of_a_row_show_both_in_registration_order() {
    let mut overrides = decorated("first");
    overrides.extend(decorated("second"));

    let row = row_patch(&overrides);
    assert_eq!(texts(&row.trailing), ["first", "second"]);
    assert_eq!(
        texts(&row.detail.as_ref().unwrap().spans),
        ["first", "second"]
    );
    assert_eq!(row.tooltip.as_deref(), Some("first\nsecond"));

    let branch = branch_patch(&overrides);
    assert_eq!(texts(&branch.trailing), ["first", "second"]);
    assert_eq!(branch.tooltip.as_deref(), Some("first\nsecond"));
}

#[test]
fn a_decoration_without_a_detail_or_tooltip_keeps_the_other_ones() {
    let mut overrides = decorated("first");
    overrides.extend(SidebarOverrides::new().with_row(
        worktree(),
        SidebarRowOverride::Decorate(
            SidebarRowPatch::new().with_trailing(SidebarSpan::text("second", SidebarTone::Muted)),
        ),
    ));

    let row = row_patch(&overrides);
    assert_eq!(texts(&row.trailing), ["first", "second"]);
    assert_eq!(texts(&row.detail.as_ref().unwrap().spans), ["first"]);
    assert_eq!(row.tooltip.as_deref(), Some("first"));
}

#[test]
fn a_plain_decoration_first_keeps_the_later_detail_and_tooltip() {
    let mut overrides = SidebarOverrides::new()
        .with_row(
            worktree(),
            SidebarRowOverride::Decorate(
                SidebarRowPatch::new()
                    .with_trailing(SidebarSpan::text("first", SidebarTone::Muted)),
            ),
        )
        .with_branch(
            feature(),
            BranchRowOverride::Decorate(
                BranchRowPatch::new().with_trailing(SidebarSpan::text("first", SidebarTone::Muted)),
            ),
        );
    overrides.extend(decorated("second"));

    let row = row_patch(&overrides);
    assert_eq!(texts(&row.trailing), ["first", "second"]);
    assert_eq!(texts(&row.detail.as_ref().unwrap().spans), ["second"]);
    assert_eq!(row.tooltip.as_deref(), Some("second"));
    let branch = branch_patch(&overrides);
    assert_eq!(texts(&branch.trailing), ["first", "second"]);
    assert_eq!(branch.tooltip.as_deref(), Some("second"));
}

#[test]
fn hiding_or_replacing_a_decorated_row_is_the_later_change() {
    let mut overrides = decorated("first");
    overrides.extend(
        SidebarOverrides::new()
            .with_row(worktree(), SidebarRowOverride::Hide)
            .with_branch(feature(), BranchRowOverride::Hide),
    );
    assert!(matches!(
        overrides.rows.get(&worktree()),
        Some(SidebarRowOverride::Hide)
    ));
    assert!(matches!(
        overrides.branches.get(&feature()),
        Some(BranchRowOverride::Hide)
    ));

    overrides.extend(decorated("second"));
    assert_eq!(texts(&row_patch(&overrides).trailing), ["second"]);
    assert_eq!(texts(&branch_patch(&overrides).trailing), ["second"]);
}
