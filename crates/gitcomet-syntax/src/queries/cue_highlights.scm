; CUE.
;
; Upstream's queries/highlights.scm from https://github.com/eonpatapon/tree-sitter-cue (MIT),
; at the revision vendor/tree-sitter-cue is vendored from. Kept here rather than in
; the vendored crate for the reason vendor/tree-sitter-vue gives: the grammar
; tracks upstream, the query is ours. GitComet's additions: `foo?:`/`foo!:`
; fields, struct-valued and top-level labels as types, and `!` left an operator.

; Includes

[
  "package"
  "import"
] @include

; Namespaces

(package_identifier) @namespace

(import_spec ["." "_"] @punctuation.special)

[
  (attr_path)
  (package_path)
] @text.uri ;; In attributes

; Attributes

(attribute) @attribute

; Conditionals

[
  "if"
  "else"
  "otherwise"
  "fallback"
] @conditional

; Repeats

[
  "for"
] @repeat

(for_clause "_" @punctuation.special)

; Keywords

[
  "let"
  "try"
] @keyword

"func" @keyword.function

[
  "in"
] @keyword.operator

; Operators

[
  "+"
  "-"
  "*"
  "/"
  "|"
  "&"
  "||"
  "&&"
  "=="
  "!="
  "<"
  "<="
  ">"
  ">="
  "=~"
  "!~"
  "!"
  "="
  "~"
  "->"
] @operator

; Variables, which the more specific patterns below override, since a
; later pattern takes precedence

(identifier) @variable

; Fields & Properties

(field
  (label
  (identifier) @field))

; `foo?:` and `foo!:` wrap the name in an `optional`/`required` node, so the
; pattern above stops matching them. Upstream's query has the same hole.

(field
  (label
    (optional (identifier) @field)))

(field
  (label
    (required (identifier) @field)))

(selector_expression
  (_)
  (identifier) @property)

; Functions

(call_expression
  function: (identifier) @function.call)
(call_expression
  function: (selector_expression
  (_)
  (identifier) @function.call))
(call_expression
  function: (builtin_function) @function.call)

(builtin_function) @function.builtin

; Parameters

(parameter
  name: (identifier) @parameter)

(labeled_argument
  label: (identifier) @parameter)

; Builtin variables

((identifier) @variable.builtin
  (#any-of? @variable.builtin "self" "__self"))

(call_expression
  function: (identifier) @function.builtin
  (#eq? @function.builtin "validator"))

; Types

(primitive_type) @type.builtin

(field
  (label (identifier) @type)
  (value (struct_lit)))

((identifier) @type
  (#match? @type "^(#|_#)"))

(source_file
  (field
    (label
      (identifier) @type))) ;; Top level identifiers are types

[
  (slice_type)
  (pointer_type)
] @type ;; In attributes

; Punctuation

[
  ","
  ":"
] @punctuation.delimiter

[ "{" "}" ] @punctuation.bracket

[ "[" "]" ] @punctuation.bracket

[ "(" ")" ] @punctuation.bracket

[ "<" ">" ] @punctuation.bracket

[
  (ellipsis)
  "?"
] @punctuation.special

(list_lit "#" @punctuation.special)

(struct_lit "#" @punctuation.special)

(spread_expression "..." @operator)

; Literals

(string) @string

[
  (escape_char)
  (escape_unicode)
] @string.escape

(number) @number

(float) @float

(multiplier) @symbol

(boolean) @boolean

[
  (null)
  (top)
  (bottom)
] @constant.builtin

; Interpolations

(interpolation "\\(" @punctuation.special (_) ")" @punctuation.special) @none

(interpolation "\\(" (identifier) @variable ")")

; Comments

(comment) @comment @spell

; Errors

(ERROR) @error
