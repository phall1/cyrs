; Variables. A definition is visible in the rest of its scope.

[
  (statement)
  (list_comprehension)
  (list_predicate)
  (pattern_comprehension)
  (let_expression)
] @local.scope

(node_pattern name: (_) @local.definition)
(edge_pattern name: (_) @local.definition)
(pattern name: (_) @local.definition)
(binding_definition name: (_) @local.definition)
(let_item name: (_) @local.definition)
(for_clause name: (_) @local.definition)
(for_clause alias: (_) @local.definition)
(unwind_clause alias: (_) @local.definition)
(projection_item alias: (_) @local.definition)
(yield_item name: (_) @local.definition !alias)
(yield_item alias: (_) @local.definition)
(list_comprehension name: (_) @local.definition)
(list_predicate name: (_) @local.definition)

[(identifier) (quoted_identifier)] @local.reference
