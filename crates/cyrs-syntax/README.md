# cyrs-syntax

Lexer, parser and syntax tree for all of GQL (ISO/IEC 39075:2024) and
openCypher 9. The tree is lossless, and there is one for any text: errors come
beside it.

```rust
let parse = cyrs_syntax::parse("MATCH (n) RETURN");
assert_eq!(parse.syntax().to_string(), "MATCH (n) RETURN");
assert_eq!(parse.errors().len(), 1);
```

Part of [cyrs](https://github.com/phall1/cyrs), a front end for Cypher and GQL.

Licensed under Apache-2.0 or MIT, as you prefer.
