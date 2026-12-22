use regex::Regex;
use std::sync::LazyLock;

/// Git's convention: a summary of about 50 characters, every line within 72.
pub const SUMMARY_SOFT_LIMIT: usize = 50;
pub const LINE_LIMIT: usize = 72;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CommitMessageParts {
    pub summary: String,
    pub body: String,
}

/// Git's convention: the summary is the first line; the body is the rest,
/// with the blank separator line consumed when present.
pub fn split(message: &str) -> CommitMessageParts {
    match message.split_once('\n') {
        Some((summary, rest)) => CommitMessageParts {
            summary: summary.to_string(),
            body: rest.strip_prefix('\n').unwrap_or(rest).to_string(),
        },
        None => CommitMessageParts {
            summary: message.to_string(),
            body: String::new(),
        },
    }
}

pub fn join(parts: &CommitMessageParts) -> String {
    if parts.body.is_empty() {
        return parts.summary.clone();
    }
    format!("{}\n\n{}", parts.summary, parts.body)
}

/// The project's commit template as the message box shows it on `branch`
/// (`None` while HEAD is detached). `{branch}` and `{ticket}` are ours: Git
/// itself does not expand them.
pub fn expand_template(template: &str, branch: Option<&str>) -> String {
    let ticket = branch.and_then(ticket_in);
    let text = template.replace("\r\n", "\n");
    let mut expanded = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(start) = rest.find('{') {
        expanded.push_str(&rest[..start]);
        rest = &rest[start..];
        let placeholders = [("{branch}", branch), ("{ticket}", ticket)];
        let Some((placeholder, value)) = placeholders
            .into_iter()
            .find(|(placeholder, _)| rest.starts_with(placeholder))
        else {
            expanded.push('{');
            rest = &rest[1..];
            continue;
        };
        rest = &rest[placeholder.len()..];
        match value {
            Some(value) => expanded.push_str(value),
            // `{ticket}: fix` without a ticket reads `fix`.
            None => {
                rest = rest
                    .strip_prefix(": ")
                    .or_else(|| rest.strip_prefix(' '))
                    .unwrap_or(rest)
            }
        }
    }
    expanded.push_str(rest);
    join(&split(&expanded))
}

/// The ticket a branch is named after: `ABC-123`, or else a number of two or
/// more digits. Anything but a letter or digit may surround it, an underscore
/// included, which `\b` would take for part of a word.
fn ticket_in(branch: &str) -> Option<&str> {
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[^A-Za-z0-9])([A-Z][A-Z0-9]*-[0-9]+)(?:$|[^A-Za-z0-9])")
            .expect("valid ticket pattern")
    });
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[^A-Za-z0-9])([0-9]{2,})(?:$|[^A-Za-z0-9])")
            .expect("valid number pattern")
    });
    KEY.captures(branch)
        .or_else(|| NUMBER.captures(branch))
        .and_then(|found| found.get(1))
        .map(|ticket| ticket.as_str())
}

/// What a message box holds, beside the template it was filled with.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MessageInBox {
    Blank,
    /// The template as it was put in, which Git refuses to commit.
    UntouchedTemplate,
    Written,
}

impl MessageInBox {
    /// Compared as committed, without surrounding whitespace.
    pub fn of(message: &str, template: Option<&str>) -> Self {
        let message = message.trim();
        if message.is_empty() {
            Self::Blank
        } else if template.is_some_and(|template| message == template.trim()) {
            Self::UntouchedTemplate
        } else {
            Self::Written
        }
    }
}

#[cfg(test)]
mod tests;
