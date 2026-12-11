//! The version a new release or hotfix suggests, from the tags so far.

use crate::git_flow::config::TopicType;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl Version {
    /// `X.Y.Z` with decimal parts and nothing else.
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        });
        let version = Self {
            major: parts.next()??,
            minor: parts.next()??,
            patch: parts.next()??,
        };
        parts.next().is_none().then_some(version)
    }
}

/// From the highest `<tag prefix>X.Y.Z` tag: `X.Y.(Z+1)` for a type that
/// starts from its own parent (hotfix), else `X.(Y+1).0` (release). `None`
/// for a type without tags, or when no tag has that shape.
pub fn suggest_version<'a>(
    topic: &TopicType,
    tags: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    if !topic.tag {
        return None;
    }
    let highest = tags
        .into_iter()
        .filter_map(|tag| Version::parse(tag.strip_prefix(topic.tag_prefix.as_str())?))
        .max()?;
    let next = if topic.start_point == topic.parent {
        Version {
            patch: highest.patch + 1,
            ..highest
        }
    } else {
        Version {
            minor: highest.minor + 1,
            patch: 0,
            ..highest
        }
    };
    Some(format!("{}.{}.{}", next.major, next.minor, next.patch))
}

#[cfg(test)]
mod tests {
    use crate::git_flow::settings::FlowPreset;
    use crate::git_flow::version::suggest_version;

    #[test]
    fn test_suggest_version_bumps_the_highest_matching_tag_per_type() {
        let config = FlowPreset::Classic.config("main");
        let topic = |id: &str| {
            let mut topic = config
                .topics
                .iter()
                .find(|topic| topic.id == id)
                .unwrap()
                .clone();
            topic.tag_prefix = "v".to_owned();
            topic
        };
        let tags = [
            "v1.2.3",
            "v1.10.0",
            "v1.9.9",
            "1.99.0",
            "v2.0",
            "v2.0.0.1",
            "v2.x.0",
            "vv3.0.0",
            "v1.10.0-rc1",
            "v+1.0.0",
        ];
        let cases = [
            ("release", Some("1.11.0")),
            ("hotfix", Some("1.10.1")),
            ("feature", None),
            ("support", None),
        ];
        for (id, expected) in cases {
            assert_eq!(
                suggest_version(&topic(id), tags).as_deref(),
                expected,
                "{id}"
            );
        }
    }

    #[test]
    fn test_suggest_version_is_empty_without_a_version_tag() {
        let config = FlowPreset::Classic.config("main");
        let release = config.topics.iter().find(|t| t.id == "release").unwrap();
        assert_eq!(suggest_version(release, ["latest", "v1"]), None);
        assert_eq!(
            suggest_version(release, ["0.0.9"]).as_deref(),
            Some("0.1.0")
        );
    }
}
