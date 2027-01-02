; The grammar extends tree-sitter-rust. Keep the shared syntax on GitComet's
; Rust palette and match contextual keywords only in their grammatical roles.
[
  "asm"
  "final"
  "ghost"
  "safe"
  (pin_specifier)
] @keyword

["do" "finally"] @keyword.control
(level_parameter "level" @keyword name: (identifier) @type)
(logic_predicate "logic" @keyword level: (identifier) @type)
(level_bound level: (identifier) @type)
(impl_item name: (identifier) @label)

; A patch row may end at the opening brace, before a contract_clause exists.
["requires" "ensures" "always" "canceled" "panics_only_if" "total_if" "spec"] @keyword
(contract_clause name: (identifier) @label)
(ghost_item name: (identifier) @function)
(prove_expression "prove" @function.special "!" @function.special)
(unicode_symbol) @operator

; AnTT inside contracts, ghost definitions and proofs is one opaque token.
(antt_text) @string.special
