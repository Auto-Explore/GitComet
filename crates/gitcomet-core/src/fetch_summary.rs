//! What a fetch changed, counted from `git fetch --porcelain` output: one
//! line per ref, `<flag> <old id> <new id> <local ref>`.

/// The ref updates one fetch made.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct FetchSummary {
    /// Remote-tracking branches that moved, fast-forward or forced.
    pub updated: usize,
    /// Of those, the forced updates.
    pub forced: usize,
    pub new_branches: usize,
    pub pruned: usize,
    /// New or updated tags.
    pub tags: usize,
    /// Updates Git refused, such as a tag that would be clobbered.
    pub rejected: usize,
}

impl FetchSummary {
    /// Counts the porcelain lines in `stdout`; anything else is ignored.
    pub fn parse(stdout: &str) -> Self {
        let mut summary = Self::default();
        for line in stdout.lines() {
            let mut chars = line.chars();
            let (Some(flag), Some(' ')) = (chars.next(), chars.next()) else {
                continue;
            };
            let mut fields = chars.as_str().split(' ');
            let (Some(old), Some(new), Some(local)) = (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if !is_object_id(old) || !is_object_id(new) {
                continue;
            }
            let tag = local.starts_with("refs/tags/");
            match flag {
                ' ' | '+' if tag => summary.tags += 1,
                ' ' => summary.updated += 1,
                '+' => {
                    summary.updated += 1;
                    summary.forced += 1;
                }
                '*' if tag => summary.tags += 1,
                '*' => summary.new_branches += 1,
                't' => summary.tags += 1,
                '-' => summary.pruned += 1,
                '!' => summary.rejected += 1,
                _ => {}
            }
        }
        summary
    }

    /// Whether the fetch changed any ref.
    pub fn changed_anything(&self) -> bool {
        self.updated + self.new_branches + self.pruned + self.tags > 0
    }

    /// "2 updated, 1 new branch, 1 pruned, 3 tags", or "Up to date".
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        let mut push = |count: usize, one: &str, many: &str| match count {
            0 => {}
            1 => parts.push(format!("1 {one}")),
            n => parts.push(format!("{n} {many}")),
        };
        push(self.updated, "updated", "updated");
        push(self.new_branches, "new branch", "new branches");
        push(self.pruned, "pruned", "pruned");
        push(self.tags, "tag", "tags");
        push(self.rejected, "rejected", "rejected");
        if parts.is_empty() {
            "Up to date".to_owned()
        } else {
            parts.join(", ")
        }
    }
}

fn is_object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZERO: &str = "0000000000000000000000000000000000000000";
    const A: &str = "7d8460f84630936355c74b54649b447c2fefbbd7";
    const B: &str = "aa4f87e00e0df9c95f811348e970c458465c43fa";

    #[test]
    fn counts_each_kind_of_ref_update() {
        let stdout = [
            format!("  {A} {B} refs/remotes/origin/main"),
            format!("+ {A} {B} refs/remotes/origin/rewritten"),
            format!("* {ZERO} {B} refs/remotes/origin/feature"),
            format!("- {A} {ZERO} refs/remotes/origin/gone"),
            format!("* {ZERO} {B} refs/tags/v2"),
            format!("t {A} {B} refs/tags/v1"),
            format!("! {A} {B} refs/tags/v0"),
            format!("= {A} {A} refs/remotes/origin/stable"),
            "From https://example.com/repo".to_owned(),
            "garbage".to_owned(),
        ]
        .join("\n");
        let summary = FetchSummary::parse(&stdout);
        assert_eq!(
            summary,
            FetchSummary {
                updated: 2,
                forced: 1,
                new_branches: 1,
                pruned: 1,
                tags: 2,
                rejected: 1,
            }
        );
        assert!(summary.changed_anything());
        assert_eq!(
            summary.label(),
            "2 updated, 1 new branch, 1 pruned, 2 tags, 1 rejected"
        );
    }

    #[test]
    fn a_fetch_that_changed_nothing_is_up_to_date() {
        let summary = FetchSummary::parse(&format!("= {A} {A} refs/remotes/origin/main\n"));
        assert!(!summary.changed_anything());
        assert_eq!(summary.label(), "Up to date");
        assert_eq!(FetchSummary::parse("").label(), "Up to date");
    }
}
