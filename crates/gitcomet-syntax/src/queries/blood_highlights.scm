; Blood
[(line_comment) (shebang)] @comment
(doc_comment) @comment.doc
[(char) (string) (raw_string) (c_string) (bytes_string) (block_string)] @string
[(string_dollar) (escape_sequence)] @string.escape
[(interpolation_name) (interpolation_expression) (dollar_hole)] @string.special
(boolean) @boolean
(number) @number

[
  (visibility) (quote_open) "namespace" "fn" "const" "struct" "enum" "type" "trait" "impl"
  "service" "layer" "bundle" "needs" "fails" "provide" "requires" "ensures" "where" "from"
  "default" "shareable" "extern" "linear" "dyn" "view" "mut" "move" "let" "as" "is" "test" "prop"
] @keyword
[
  "if" "else" "match" "while" "loop" "for" "in" "break" "continue" "return"
  "try" "catch" "fail" "assert" "defer" "errdefer" "scope" "fork" "all" "race" "race_ok" "with_timeout"
] @keyword.control

(namespace_item [(identifier) (raw_identifier)] @namespace)
[(attribute) (pin)] @attribute
(const_item [(identifier) (raw_identifier)] @constant . ":")
(self) @variable.special
[(self_type) (scalar_type)] @type.builtin
(type_segment [(identifier) (raw_identifier)] @type)
(type_parameter name: (_) @type)
(type_item [(identifier) (raw_identifier)] @type)
(struct_item [(identifier) (raw_identifier)] @type)
(enum_item [(identifier) (raw_identifier)] @type)
(trait_item [(identifier) (raw_identifier)] @type.interface)
(service_item [(identifier) (raw_identifier)] @type.interface)
(layer_item [(identifier) (raw_identifier)] @type)
(bundle_item [(identifier) (raw_identifier)] @type)
(needs_clause (brace_list [(identifier) (raw_identifier)] @type))
(fails_clause (brace_list [(identifier) (raw_identifier)] @type))
(fails_clause (path (path_segment) @type))

(manifest_item ["Workspace" "Package"] @constructor)
(variant name: (_) @constructor)
(implicit_variant) @constructor
(field name: (_) @property)
(field_initializer name: (_) @property)
(attribute_argument key: (_) @property)
(path (path_segment) . (path_segment) @property)
(member_expr property: (_) @property)
(applied_member_expr property: (_) @property)
(construct_expr (path (path_segment) @constructor .))
(construct_expr (member_expr property: (_) @constructor))

; In a dotted declaration, only the name before the parameter list is a function.
(fn_item [(identifier) (raw_identifier)] @function . [(type_parameters) (parameters)])
(parameter name: (_) @variable.parameter)
(closure_parameter name: (_) @variable.parameter)
(block_params name: (_) @variable.parameter)
(argument label: (_) @variable.parameter)
; Both ordinary and generic calls use the function field.
(_ function: (primary (path (path_segment) @function .)))
(_ function: (member_expr property: (_) @function.method))
(_ function: (applied_member_expr property: (_) @function.method))

["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["." "::" "," ":" ";"] @punctuation.delimiter
[
  "=" "==" "!=" "!" "&&" "||" "??" "?" "->" "=>" ".." "..=" "..."
  "<" "<=" ">" ">=" "+" "-" "*" "/" "%" "~" "&" "|" "^" "<<" ">>"
  "+=" "-=" "*=" "/=" "%=" "&=" "|=" "^=" "<<=" ">>="
] @operator
