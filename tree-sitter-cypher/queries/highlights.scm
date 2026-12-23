; Highlighting for openCypher and GQL. A keyword is an anonymous node named by
; its upper-case word, whatever the case in the source. A soft keyword that is
; used as a name is an `identifier`. Later patterns take precedence.

(comment) @comment

; --- Names ---

[(identifier) (quoted_identifier)] @variable
(property_name) @property
(label_name) @type
(type_name) @type.builtin
[(parameter) (substituted_parameter)] @variable.parameter

(function_call name: (identifier) @function.call)
(function_call
  name: (property_expression property: (property_name) @function.call))
(procedure_name (identifier) @function.call)
(procedure_name (property_name) @function.call)

(function_call
  name: (identifier) @function.builtin
  (#match? @function.builtin "^(?i)(abs|avg|ceil|ceiling|char_length|coalesce|collect|collect_list|count|date|datetime|duration|elements|endnode|exists|floor|head|id|keys|labels|last|left|length|lower|max|min|nodes|normalize|nullif|path_length|properties|range|relationships|replace|reverse|right|round|size|split|sqrt|startnode|substring|sum|tail|time|tointeger|tofloat|tostring|trim|type|upper)$"))

; --- Literals ---

(integer) @number
(float) @number.float
(boolean) @boolean
(null) @constant.builtin
[(string) (byte_string)] @string
(quantifier) @operator

; --- Keywords ---

[
  "ACYCLIC" "ALL" "ANY" "AS" "ASC" "ASCENDING" "AT" "BINDING" "BINDINGS" "BY"
  "CALL" "CHARACTERISTICS" "CLOSE" "COMMIT" "COPY" "CREATE" "DAY" "DELETE"
  "DESC" "DESCENDING" "DESTINATION" "DETACH" "DIFFERENT" "DIRECTED" "DISTINCT"
  "DROP" "EDGE" "EDGES" "ELEMENT" "ELEMENTS" "END" "EXCEPT" "EXCLUDE" "FALSE"
  "FILTER" "FINISH" "FIRST" "FOR" "FROM" "GRAPH" "GROUP" "GROUPS" "HAVING" "IF"
  "INSERT" "INTERSECT" "KEEP" "LABELED" "LAST" "LET" "LIKE" "LIMIT" "MATCH"
  "MERGE" "MONTH" "NEXT" "NFC" "NFD" "NFKC" "NFKD" "NODE" "NODETACH"
  "NORMALIZED" "NULL" "NULLS" "OF" "OFFSET" "ON" "ONLY" "OPTIONAL" "ORDER"
  "OTHERWISE" "PARAMETER" "PARAMETERS" "PATH" "PATHS" "PROPERTY" "READ"
  "RELATIONSHIP" "RELATIONSHIPS" "REMOVE" "REPEATABLE" "REPLACE" "RESET"
  "RETURN" "ROLLBACK" "SCHEMA" "SECOND" "SELECT" "SESSION" "SET" "SHORTEST"
  "SIMPLE" "SKIP" "SOURCE" "START" "TABLE" "TIME" "TO" "TRAIL" "TRANSACTION"
  "TRUE" "TYPE" "TYPED" "UNDIRECTED" "UNION" "UNKNOWN" "UNWIND" "USE" "VALUE"
  "VARIABLE" "VERTEX" "WALK" "WHERE" "WITH" "WRITE" "YEAR" "YIELD" "ZONE"
] @keyword

; `WITH OFFSET i`, `WITH ORDINALITY i`
(for_clause "WITH" . (identifier) @keyword)

["CASE" "WHEN" "THEN" "ELSE"] @keyword.conditional
(case_expression "END" @keyword.conditional)

[
  "AND" "CONTAINS" "DIV" "ENDS" "IN" "IS" "NOT" "OR" "STARTS" "XOR"
] @keyword.operator

["EXISTS" "NONE" "SINGLE" "SHORTESTPATH" "ALLSHORTESTPATHS"] @function.builtin
(list_predicate ["ALL" "ANY"] @function.builtin)
(catalog_statement "EXISTS" @keyword)
(session_statement "EXISTS" @keyword)

["CURRENT_SCHEMA" "HOME_SCHEMA"] @constant.builtin

; --- Operators and punctuation ---

[
  "=" "<>" "!=" "<" "<=" ">" ">=" "=~" "+" "-" "*" "/" "%" "^" "||" "+=" "!"
  "&" "|+|" "=>" "?" "->" "<-" "<->" "--" "-->" "<--" "<-->" "~" "~>" "<~"
] @operator

["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," ";" ":" "::" "." ".." "./" "../" "|"] @punctuation.delimiter
