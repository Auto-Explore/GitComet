use crate::catalog::PAGES;
use anyhow::{Context, ensure};
use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::process::Command;
use tree_sitter::{Node, Parser};

#[expect(
    clippy::disallowed_methods,
    reason = "The command-line report exits before the GPUI event loop starts"
)]
pub fn report(names: Vec<String>) -> anyhow::Result<()> {
    let names = if names.is_empty() {
        PAGES
            .iter()
            .flat_map(|page| page.calls.split_whitespace())
            .collect()
    } else {
        names.iter().map(String::as_str).collect()
    };
    let files = Command::new("git")
        .args(["ls-files", "-z", "--", "crates/*/src/*.rs"])
        .output()?;
    ensure!(
        files.status.success(),
        "{}",
        String::from_utf8_lossy(&files.stderr)
    );
    ensure!(
        !files.stdout.is_empty(),
        "Run --usage from the workspace root"
    );
    let mut parser = parser()?;
    let mut out = BufWriter::new(std::io::stdout().lock());
    writeln!(
        out,
        "Location\tFunction\tComponent\tArguments or fields\tChained methods"
    )?;
    for path in std::str::from_utf8(&files.stdout)?
        .split_terminator('\0')
        .filter(|path| in_scope(path))
    {
        let source = std::fs::read_to_string(path).with_context(|| path.to_owned())?;
        scan(&mut parser, path, &source, &names, &mut out)?;
    }
    out.flush()?;
    Ok(())
}

pub fn in_scope(path: &str) -> bool {
    path.contains("/src/")
        && !path.split('/').any(|name| {
            matches!(
                name,
                "test" | "tests" | "tests.rs" | "smoke_tests" | "smoke_tests.rs" | "benches"
            ) || name.starts_with("test_")
                || name.starts_with("benchmarks")
                || name.ends_with("_tests.rs")
                || name.ends_with("_test.rs")
                || name.ends_with("_test_support.rs")
                || name.ends_with("_bench.rs")
                || name.ends_with("_benchmark.rs")
        })
}

pub fn parser() -> anyhow::Result<Parser> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_rust::LANGUAGE.into())?;
    Ok(parser)
}

pub fn scan(
    parser: &mut Parser,
    path: &str,
    source: &str,
    names: &HashSet<&str>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let tree = parser
        .parse(source, None)
        .with_context(|| path.to_owned())?;
    let file = Source {
        path,
        source,
        names,
    };
    file.visit(tree.root_node(), "", out)?;
    Ok(())
}

struct Source<'a> {
    path: &'a str,
    source: &'a str,
    names: &'a HashSet<&'a str>,
}

fn requires_test(predicate: &str) -> bool {
    let Some((kind, list)) = predicate.strip_suffix(')').and_then(|s| s.split_once('(')) else {
        return matches!(
            predicate,
            "test" | "feature=\"test-support\"" | "feature=\"benchmarks\""
        );
    };
    let mut depth = 0;
    let mut terms = list.split_terminator(|ch| {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        ch == ',' && depth == 0
    });
    match kind {
        "all" => terms.any(requires_test),
        "any" => terms.all(requires_test),
        _ => false,
    }
}

impl Source<'_> {
    fn text(&self, node: Node<'_>) -> &str {
        &self.source[node.byte_range()]
    }

    fn test_only(&self, node: Node<'_>) -> bool {
        let mut previous = node.prev_named_sibling();
        while let Some(attr) = previous {
            match attr.kind() {
                "attribute_item" => {
                    let text = self.text(attr).split_whitespace().collect::<String>();
                    if text == "#[test]"
                        || text == "#[gpui::test]"
                        || text
                            .strip_prefix("#[cfg(")
                            .and_then(|s| s.strip_suffix(")]"))
                            .is_some_and(requires_test)
                    {
                        return true;
                    }
                }
                "line_comment" | "block_comment" => {}
                _ => break,
            }
            previous = attr.prev_named_sibling();
        }
        false
    }

    fn visit<'a>(
        &'a self,
        node: Node<'_>,
        mut function: &'a str,
        out: &mut impl Write,
    ) -> std::io::Result<()> {
        match node.kind() {
            "mod_item" | "impl_item" | "function_item" if self.test_only(node) => return Ok(()),
            "function_item" => {
                if let Some(name) = node.child_by_field_name("name") {
                    function = self.text(name);
                }
            }
            "call_expression" | "struct_expression" => {
                if let Some((component, line)) = self.component(node) {
                    write!(
                        out,
                        "{}:{line}\t{function}\t{component}\t{}\t",
                        self.path,
                        self.arguments(node)
                    )?;
                    self.chain(node, out)?;
                    writeln!(out)?;
                }
            }
            _ => {}
        }
        for child in node.named_children(&mut node.walk()) {
            self.visit(child, function, out)?;
        }
        Ok(())
    }

    fn concrete_owner(&self, name: Node<'_>) -> Option<&str> {
        let path = name.child_by_field_name("path")?;
        let owner = if self.text(path) == "Self" && !self.names.contains(self.text(name)) {
            std::iter::successors(name.parent(), |node| node.parent())
                .find(|node| node.kind() == "impl_item")?
                .child_by_field_name("type")?
        } else if path.kind() == "generic_type" {
            path
        } else {
            return None;
        };
        match owner.kind() {
            "generic_type" => Some(self.text(owner.child_by_field_name("type")?)),
            "type_identifier" | "scoped_type_identifier" => Some(self.text(owner)),
            _ => None,
        }
    }

    fn component(&self, node: Node<'_>) -> Option<(&str, usize)> {
        let mut name = node
            .child_by_field_name("function")
            .or_else(|| node.child_by_field_name("name"))?;
        if name.kind() == "generic_function" {
            name = name.child_by_field_name("function")?;
        }
        let normalized;
        let mut path = match name.kind() {
            "field_expression" => {
                let field = name.child_by_field_name("field")?;
                let method = format!(".{}", self.text(field));
                return Some((
                    self.names.get(method.as_str())?,
                    field.start_position().row + 1,
                ));
            }
            "identifier" | "type_identifier" => self.text(name),
            "scoped_identifier" | "scoped_type_identifier" => {
                if let Some(owner) = self.concrete_owner(name) {
                    let method = self.text(name.child_by_field_name("name")?);
                    normalized = format!("{owner}::{method}");
                    &normalized
                } else {
                    self.text(name)
                }
            }
            _ => return None,
        };
        while !self.names.contains(path) {
            path = path.split_once("::")?.1;
        }
        Some((self.names.get(path)?, node.start_position().row + 1))
    }

    fn arguments(&self, node: Node<'_>) -> String {
        let compact = |part| {
            self.text(part)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        if let Some(fields) = node.child_by_field_name("body") {
            return fields
                .named_children(&mut fields.walk())
                .filter(|field| {
                    matches!(
                        field.kind(),
                        "field_initializer" | "shorthand_field_initializer"
                    )
                })
                .map(compact)
                .collect::<Vec<_>>()
                .join(", ");
        }
        let Some(args) = node.child_by_field_name("arguments") else {
            return String::new();
        };
        let parts = args
            .named_children(&mut args.walk())
            .filter(|arg| !arg.is_extra())
            .map(|arg| {
                if arg.kind() == "closure_expression"
                    && arg
                        .child_by_field_name("parameters")
                        .is_some_and(|params| self.text(params) != "||")
                {
                    return "…".to_owned();
                }
                let text = compact(arg);
                if text.len() > 120 {
                    "…".to_owned()
                } else {
                    text
                }
            })
            .collect::<Vec<_>>();
        format!("({})", parts.join(", "))
    }

    fn chain(&self, mut node: Node<'_>, out: &mut impl Write) -> std::io::Result<()> {
        while let Some(field) = node.parent()
            && field.kind() == "field_expression"
            && let Some(method) = field.child_by_field_name("field")
            && let Some(call) = field.parent()
            && call.kind() == "call_expression"
        {
            write!(out, ".{}{}", self.text(method), self.arguments(call))?;
            node = call;
        }
        Ok(())
    }
}
