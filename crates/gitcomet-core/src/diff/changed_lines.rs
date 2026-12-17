use super::{unified_diff_file_path, unquote_git_path};
use crate::domain::{Diff, DiffLine, DiffLineKind, UnifiedHunkRange, parse_unified_hunk_header};

const INVALID: &str = "Git returned an incomplete or unsupported diff.";

pub fn changed_lines_text(diff: &Diff) -> Result<String, &'static str> {
    if diff.lines.is_empty() {
        return Err("The commit has no file changes.");
    }
    if diff
        .lines
        .last()
        .is_some_and(|line| line.text.starts_with(Diff::TRUNCATION_NOTICE_PREFIX))
    {
        return Err("The changes are too large to copy in full.");
    }
    let mut text = String::new();
    for file in diff
        .lines
        .chunk_by(|_, next| !next.text.starts_with("diff --git "))
    {
        if !file[0].text.starts_with("diff --git ") {
            return Err(INVALID);
        }
        let mut sections = file.chunk_by(|_, next| next.kind != DiffLineKind::Hunk);
        let headers = sections.next().ok_or(INVALID)?;
        let path =
            unified_diff_file_path(headers.iter().map(|line| line.text.as_ref())).ok_or(INVALID)?;
        if !text.is_empty() {
            text.push('\n');
        }
        append_path(&mut text, &path);
        let start = text.len();
        let mut empty_change = None;
        let mut binary_change = "Binary file changed\n";
        for header in &headers[1..] {
            let line = header.text.as_ref();
            if let Some(from) = line.strip_prefix("rename from ") {
                text.push_str("Renamed from ");
                append_path(&mut text, &unquote_git_path(from));
            } else if let Some(from) = line.strip_prefix("copy from ") {
                text.push_str("Copied from ");
                append_path(&mut text, &unquote_git_path(from));
            } else if line.starts_with("old mode ") || line.starts_with("new mode ") {
                text.push_str(line);
                text.push('\n');
            } else if line.starts_with("Binary files ") {
                text.push_str(binary_change);
            } else if line.starts_with("new file mode ") {
                empty_change = Some("Added empty file\n");
                binary_change = "Binary file added\n";
            } else if line.starts_with("deleted file mode ") {
                empty_change = Some("Deleted empty file\n");
                binary_change = "Binary file deleted\n";
            }
        }
        for hunk in sections {
            append_hunk(&mut text, hunk)?;
        }
        if text.len() == start {
            text.push_str(empty_change.ok_or(INVALID)?);
        }
    }
    if text.contains('\0') {
        return Err("The changes contain null bytes. Use Export → Patch instead.");
    }
    Ok(text)
}

fn append_path(text: &mut String, path: &str) {
    if path.chars().any(char::is_control) {
        text.push_str(&format!("{path:?}"));
    } else {
        text.push_str(path);
    }
    text.push('\n');
}

fn range(start: u64, count: u64) -> String {
    match count {
        0 => format!("{},0", start.saturating_sub(1)),
        1 => start.to_string(),
        _ => format!("{start},{count}"),
    }
}

fn append_hunk(text: &mut String, hunk: &[DiffLine]) -> Result<(), &'static str> {
    let (header, mut lines) = hunk.split_first().ok_or(INVALID)?;
    let header = parse_unified_hunk_header(header.text.as_bytes()).ok_or(INVALID)?;
    let [base] = header.parents.as_slice() else {
        return Err(INVALID);
    };
    let first = |side: UnifiedHunkRange| u64::from(side.start) + u64::from(side.count == 0);
    let mut old = first(*base);
    let mut new = first(header.result);
    while let Some((line, tail)) = lines.split_first() {
        if line.kind == DiffLineKind::Context {
            if !line.text.starts_with("\\") {
                old += 1;
                new += 1;
            }
            lines = tail;
            continue;
        }
        let (old_start, new_start) = (old, new);
        let mut count = 0;
        for change in lines {
            match change.kind {
                DiffLineKind::Remove => old += 1,
                DiffLineKind::Add => new += 1,
                DiffLineKind::Context if change.text.starts_with("\\") => {}
                DiffLineKind::Context => break,
                _ => return Err(INVALID),
            }
            count += 1;
        }
        let removed = range(old_start, old - old_start);
        let added = range(new_start, new - new_start);
        text.push_str(&format!("@@ -{removed} +{added} @@\n"));
        let (changes, tail) = lines.split_at(count);
        for change in changes {
            text.push_str(&change.text);
            text.push('\n');
        }
        lines = tail;
    }
    if old != first(*base) + u64::from(base.count)
        || new != first(header.result) + u64::from(header.result.count)
    {
        return Err(INVALID);
    }
    Ok(())
}
