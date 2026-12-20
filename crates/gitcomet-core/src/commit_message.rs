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

#[cfg(test)]
mod tests;
