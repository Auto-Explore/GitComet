//! The version a new release or hotfix suggests, from the tags so far.

use crate::git_flow::config::TopicType;

/// How a version tag is written. A tie between `1.0` and `1.0.0` takes the
/// three-part form.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Form {
    MajorMinor,
    MajorMinorPatch,
}

/// `X.Y` reads as `X.Y.0`.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    form: Form,
}

impl Version {
    /// `X.Y` or `X.Y.Z` with decimal parts and nothing else.
    fn parse(text: &str) -> Option<Self> {
        let parts = text
            .split('.')
            .map(|part| {
                (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
                    .then(|| part.parse().ok())
                    .flatten()
            })
            .collect::<Option<Vec<u64>>>()?;
        let (form, patch) = match parts[..] {
            [_, _] => (Form::MajorMinor, 0),
            [_, _, patch] => (Form::MajorMinorPatch, patch),
            _ => return None,
        };
        Some(Self {
            major: parts[0],
            minor: parts[1],
            patch,
            form,
        })
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.form {
            Form::MajorMinor => write!(f, "{}.{}", self.major, self.minor),
            Form::MajorMinorPatch => write!(f, "{}.{}.{}", self.major, self.minor, self.patch),
        }
    }
}

/// From the highest `<tag prefix>X.Y.Z` or `<tag prefix>X.Y` tag:
/// `X.Y.(Z+1)` for a type that starts from its own parent (hotfix), else
/// the next minor written as that tag is (release: `1.0` gives `1.1`,
/// `1.0.0` gives `1.1.0`). `None` for a type without tags, or when no tag
/// has that shape.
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
            form: Form::MajorMinorPatch,
            ..highest
        }
    } else {
        Version {
            minor: highest.minor + 1,
            patch: 0,
            ..highest
        }
    };
    Some(next.to_string())
}

#[cfg(test)]
mod tests {
    use crate::git_flow::config::TopicType;
    use crate::git_flow::settings::FlowPreset;
    use crate::git_flow::version::suggest_version;

    fn topic(id: &str) -> TopicType {
        let mut topic = FlowPreset::Classic
            .config("main")
            .topics
            .into_iter()
            .find(|topic| topic.id == id)
            .unwrap();
        topic.tag_prefix = "v".to_owned();
        topic
    }

    #[test]
    fn test_suggest_version_bumps_the_highest_version_tag_per_type() {
        let cases: [(&[&str], Option<&str>, Option<&str>); 13] = [
            (
                &["v1.2.3", "v1.10.0", "v1.9.9"],
                Some("1.11.0"),
                Some("1.10.1"),
            ),
            (&["v1.0"], Some("1.1"), Some("1.0.1")),
            (&["v1.0.0"], Some("1.1.0"), Some("1.0.1")),
            (&["v1.4", "v1.3.7"], Some("1.5"), Some("1.4.1")),
            (&["v1.3.7", "v1.3"], Some("1.4.0"), Some("1.3.8")),
            (&["v1.3", "v1.3.0"], Some("1.4.0"), Some("1.3.1")),
            (&["v2.0", "v1.9.9"], Some("2.1"), Some("2.0.1")),
            (&["0.0.9", "v0.0.9"], Some("0.1.0"), Some("0.0.10")),
            (&["v1", "latest", "v1.x", "v.1", "v1.", "v1..2"], None, None),
            (
                &["v2.0.0.1", "vv3.0.0", "v1.10.0-rc1", "v+1.0.0"],
                None,
                None,
            ),
            (&["1.99.0", "1.99"], None, None),
            (&["v1.2.3", "v9"], Some("1.3.0"), Some("1.2.4")),
            (&[], None, None),
        ];
        for (tags, release, hotfix) in cases {
            assert_eq!(
                suggest_version(&topic("release"), tags.iter().copied()).as_deref(),
                release,
                "release from {tags:?}"
            );
            assert_eq!(
                suggest_version(&topic("hotfix"), tags.iter().copied()).as_deref(),
                hotfix,
                "hotfix from {tags:?}"
            );
        }
    }

    #[test]
    fn test_suggest_version_is_empty_for_a_type_without_tags() {
        for id in ["feature", "support"] {
            assert_eq!(
                suggest_version(&topic(id), ["v1.0", "v1.0.0"]),
                None,
                "{id}"
            );
        }
    }
}
