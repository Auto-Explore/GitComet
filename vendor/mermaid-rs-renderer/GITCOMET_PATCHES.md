# GitComet Mermaid renderer patches

Upstream: mermaid-rs-renderer 0.3.1, MIT, https://github.com/1jehuang/mermaid-rs-renderer.
The checked-in source is the published crate, with these focused changes:

* Expose the parser's header recognizer. Require an explicit flowchart direction
  for inferred Markdown fences; edge-only ordinary code stays code.
* Extract the CLI's pure source configuration merger into source_config.rs, so
  the application can apply init directives without enabling the CLI. Publish
  the leaf options it implements for unsupported-setting diagnostics.
* Measure text using gitcomet-fonts. Remove system font discovery and the disk
  font cache. Cache up to 2048 exact text widths with bounded key lengths. Fall back to the same bundled sans family used by SVG decoding.
  Read glyph advances with skrifa, which gpui already links, instead of
  upstream's unmaintained ttf-parser.
* Build as a workspace member and inherit every dependency from the root
  workspace manifest, so the renderer cannot drift onto second copies (it had
  fontdb 0.23 and lru 0.18 beside the workspace's 0.24 and 0.19). Match usvg to
  resvg's version so their SVG tree types agree in the PNG output path.
  That path hands system fonts to usvg 0.51 through its `Resolvers`.
  Restore the five comparison fixtures used by upstream's unit tests from the
  published crate's source revision, `2f993bd79a55235eb59a34d807852276ba25bea7`,
  so unit tests and doc examples build with workspace checks, including
  `--all-targets`. Two upstream clippy style lints are allowed. The manifest
  drops `homepage`, which repeats `repository` and which Cargo warns about.
* Align the upstream parser test with the explicit-header requirement. Check
  subgraph entry alignment using node centers, independently of edge ports
  that are deliberately spaced apart for multiple incoming connections.

GitComet uses strict parsing, then configuration, layout and SVG exactly once.
Font selection, YAML frontmatter and SVG checks live in gitcomet-diagrams.
The upstream convenience APIs are retained for compatibility; GitComet does
not use them. Corpus attribution and regression expectations live alongside
GitComet's tests.

* Fix requirement labels to place their baseline below the top padding. Header
  and first body lines previously crossed the box border and divider.
* Decode the HTML label subset Mermaid enables by default (`htmlLabels`) in
  `label_markup.rs`, before measuring and wrapping. Known inline tags are
  removed, `<br>`, block elements and list items become lines, and HTML and
  Mermaid (`#quot;`) entities become characters. Unknown tags such as
  `<<interface>>` or `Vec<T>` stay literal. Line trimming and word wrapping
  keep `&nbsp;` and other explicit spaces. Styling is not rendered yet.
