//! The user's own templates for `.gitignore` and `.gitattributes`.

use crate::{gitattributes::GITATTRIBUTES_FILE_NAME, gitignore};
use std::{
    io::{self, Read as _},
    path::Path,
    sync::Arc,
};

pub const MAX_TEMPLATE_BYTES: u64 = 256 * 1024;

/// The file in a repository's root that a template goes into.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum TemplateFile {
    Gitignore,
    Gitattributes,
}

impl TemplateFile {
    pub const ALL: [Self; 2] = [Self::Gitignore, Self::Gitattributes];

    pub fn name(self) -> &'static str {
        match self {
            Self::Gitignore => gitignore::FILE_NAME,
            Self::Gitattributes => GITATTRIBUTES_FILE_NAME,
        }
    }
}

/// A template that can be added.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Template {
    file: TemplateFile,
    name: String,
    contents: Vec<u8>,
}

/// Why a file in the folder cannot be used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TemplateRefusal {
    Name,
    Unreadable,
    TooLarge,
    NotText,
    Empty,
}

/// A file in the templates folder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListedTemplate {
    pub file: TemplateFile,
    pub name: String,
    pub template: Result<Arc<Template>, TemplateRefusal>,
}

/// The file in the repository is in an encoding that lines can't be added to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotText;

impl Template {
    pub fn new(
        file: TemplateFile,
        name: String,
        mut contents: Vec<u8>,
    ) -> Result<Self, TemplateRefusal> {
        if name.contains(char::is_control) {
            return Err(TemplateRefusal::Name);
        }
        if contents.len() as u64 > MAX_TEMPLATE_BYTES {
            return Err(TemplateRefusal::TooLarge);
        }
        if !is_text(&contents) {
            return Err(TemplateRefusal::NotText);
        }
        if contents.starts_with(UTF8_BOM) {
            contents.drain(..UTF8_BOM.len());
        }
        if contents.trim_ascii().is_empty() {
            return Err(TemplateRefusal::Empty);
        }
        Ok(Self {
            file,
            name,
            contents,
        })
    }

    pub fn file(&self) -> TemplateFile {
        self.file
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// What is added: a comment with the name, then every line as it is.
    fn block(&self) -> Vec<Vec<u8>> {
        let heading = format!("# {}", self.name).into_bytes();
        std::iter::once(heading)
            .chain(lines(&self.contents).map(<[u8]>::to_vec))
            .collect()
    }
}

const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";

/// Git reads these files byte by byte, so any encoding that keeps ASCII as it
/// is will do.
fn is_text(bytes: &[u8]) -> bool {
    !bytes.contains(&0) && !bytes.starts_with(b"\xff\xfe") && !bytes.starts_with(b"\xfe\xff")
}

/// Without line endings, and without an empty line for the one at the end.
fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .strip_suffix(b"\n")
        .unwrap_or(bytes)
        .split(|byte| *byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

/// `existing` with the whole template at its end, or `None` when it already
/// holds it. Lines are never left out: the last one that matches wins, so an
/// earlier copy of a line does not stand in for this one.
pub fn append(existing: &[u8], template: &Template) -> Result<Option<Vec<u8>>, NotText> {
    if !is_text(existing) {
        return Err(NotText);
    }
    let block = template.block();
    let present = lines(existing.strip_prefix(UTF8_BOM).unwrap_or(existing)).collect::<Vec<_>>();
    if present.windows(block.len()).any(|window| window == block) {
        return Ok(None);
    }
    let style = if existing.contains(&b'\n') {
        existing
    } else {
        &template.contents
    };
    let newline: &[u8] = if style.windows(2).any(|pair| pair == b"\r\n") {
        b"\r\n"
    } else {
        b"\n"
    };
    let mut out = existing.to_vec();
    if !existing.is_empty() {
        if !existing.ends_with(b"\n") {
            out.extend_from_slice(newline);
        }
        if present.last().is_some_and(|line| !line.is_empty()) {
            out.extend_from_slice(newline);
        }
    }
    for line in block {
        out.extend_from_slice(&line);
        out.extend_from_slice(newline);
    }
    Ok(Some(out))
}

/// Every template in the folder, sorted by file and name. A folder that does
/// not exist holds none.
pub fn list(folder: &Path) -> io::Result<Vec<ListedTemplate>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut listed = Vec::new();
    for entry in entries {
        let entry = entry?;
        let file_name = entry.file_name();
        let shown = file_name.to_string_lossy();
        let Some((file, name)) = named(&shown) else {
            continue;
        };
        let path = entry.path();
        // Follows links: the folder is the user's own.
        let template = match std::fs::metadata(&path) {
            Ok(metadata) if !metadata.is_file() => continue,
            _ if file_name.to_str().is_none() => Err(TemplateRefusal::Name),
            Ok(_) => {
                read(&path).and_then(|contents| Template::new(file, name.to_owned(), contents))
            }
            Err(_) => Err(TemplateRefusal::Unreadable),
        };
        listed.push(ListedTemplate {
            file,
            name: name.to_owned(),
            template: template.map(Arc::new),
        });
    }
    listed.sort_by_cached_key(|listed| {
        (listed.file, listed.name.to_lowercase(), listed.name.clone())
    });
    Ok(listed)
}

/// `Rust.gitignore` is named `Rust`; a bare `.gitignore` keeps its whole name.
fn named(file_name: &str) -> Option<(TemplateFile, &str)> {
    TemplateFile::ALL.into_iter().find_map(|file| {
        let split = file_name.len().checked_sub(file.name().len())?;
        let (name, ending) = file_name.split_at_checked(split)?;
        ending
            .eq_ignore_ascii_case(file.name())
            .then_some((file, if name.is_empty() { file_name } else { name }))
    })
}

fn read(path: &Path) -> Result<Vec<u8>, TemplateRefusal> {
    let mut contents = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_TEMPLATE_BYTES + 1).read_to_end(&mut contents))
        .map_err(|_| TemplateRefusal::Unreadable)?;
    Ok(contents)
}

#[cfg(test)]
mod tests;
