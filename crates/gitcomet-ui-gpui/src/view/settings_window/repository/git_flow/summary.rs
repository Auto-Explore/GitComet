//! One branch type read back as a sentence, so a row of fields can be
//! checked against what it will do.

use gitcomet_core::git_flow::config::{BaseBranch, MergeStrategy, TopicType};

fn finish(topic: &TopicType) -> Option<String> {
    let verb = match topic.upstream_strategy {
        MergeStrategy::None => return Some("is never finished".to_owned()),
        MergeStrategy::Merge => "merges into",
        MergeStrategy::Rebase => "is rebased onto",
        MergeStrategy::Squash => "is squashed into",
    };
    if topic.parent.is_empty() {
        return None;
    }
    let tag = match (topic.tag, topic.tag_prefix.as_str()) {
        (false, _) => String::new(),
        (true, "") => ", with a tag".to_owned(),
        (true, prefix) => format!(", with a tag prefixed {prefix}"),
    };
    Some(format!("{verb} {} when finished{tag}", topic.parent))
}

/// The base branches that update from the branch `topic` finishes into.
fn followers<'a>(topic: &TopicType, bases: &'a [BaseBranch]) -> Vec<&'a str> {
    if topic.upstream_strategy == MergeStrategy::None {
        return Vec::new();
    }
    bases
        .iter()
        .filter(|base| base.auto_update && base.parent.as_deref() == Some(topic.parent.as_str()))
        .map(|base| base.name.as_str())
        .collect()
}

/// `None` while the row lacks a name or a branch the sentence needs.
pub(super) fn topic_summary(topic: &TopicType, bases: &[BaseBranch]) -> Option<String> {
    if topic.id.is_empty() || topic.start_point.is_empty() {
        return None;
    }
    let mut text = format!(
        "A {} branch starts from {} and {}.",
        topic.id,
        topic.start_point,
        finish(topic)?
    );
    match followers(topic, bases).as_slice() {
        [] => {}
        [one] => text.push_str(&format!(" {one} then updates from {}.", topic.parent)),
        several => text.push_str(&format!(
            " {} then update from {}.",
            several.join(" and "),
            topic.parent
        )),
    }
    if topic.worktree {
        text.push_str(" It starts in a worktree of its own.");
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::topic_summary;
    use gitcomet_core::git_flow::config::{FlowConfig, MergeStrategy};
    use gitcomet_core::git_flow::settings::FlowPreset;

    fn classic() -> FlowConfig {
        FlowPreset::Classic.config("main")
    }

    fn summary(config: &FlowConfig, id: &str) -> Option<String> {
        let topic = config.topics.iter().find(|topic| topic.id == id).unwrap();
        topic_summary(topic, &config.bases)
    }

    #[test]
    fn test_topic_summary_reads_the_classic_types() {
        let mut config = classic();
        config.bases[1].auto_update = true;
        for topic in &mut config.topics {
            topic.tag_prefix = if topic.id == "release" { "v" } else { "" }.to_owned();
        }
        assert_eq!(
            summary(&config, "feature").as_deref(),
            Some("A feature branch starts from develop and merges into develop when finished.")
        );
        assert_eq!(
            summary(&config, "release").as_deref(),
            Some(
                "A release branch starts from develop and merges into main when finished, \
                 with a tag prefixed v. develop then updates from main."
            )
        );
        assert_eq!(
            summary(&config, "hotfix").as_deref(),
            Some(
                "A hotfix branch starts from main and merges into main when finished, \
                 with a tag. develop then updates from main."
            )
        );
        assert_eq!(
            summary(&config, "support").as_deref(),
            Some("A support branch starts from main and is never finished.")
        );
    }

    #[test]
    fn test_topic_summary_names_the_method_and_the_worktree() {
        let mut config = classic();
        config.bases[1].auto_update = false;
        let feature = &mut config.topics[0];
        feature.upstream_strategy = MergeStrategy::Squash;
        feature.worktree = true;
        assert_eq!(
            summary(&config, "feature").as_deref(),
            Some(
                "A feature branch starts from develop and is squashed into develop when \
                 finished. It starts in a worktree of its own."
            )
        );
        config.topics[0].upstream_strategy = MergeStrategy::Rebase;
        config.topics[0].worktree = false;
        assert_eq!(
            summary(&config, "feature").as_deref(),
            Some("A feature branch starts from develop and is rebased onto develop when finished.")
        );
    }

    #[test]
    fn test_topic_summary_waits_for_a_complete_row() {
        let mut config = classic();
        config.topics[0].parent.clear();
        assert_eq!(summary(&config, "feature"), None);
        let mut config = classic();
        config.topics[0].start_point.clear();
        assert_eq!(summary(&config, "feature"), None);
        let mut config = classic();
        config.topics[0].id.clear();
        assert_eq!(topic_summary(&config.topics[0], &config.bases), None);
    }
}
