# cyrs-fmt

The formatter. It keeps comments, never changes what a query means, and leaves
text with syntax errors alone.

```rust
assert_eq!(cyrs_fmt::format("match (n) return n"), "MATCH (n)\nRETURN n\n");
```

Part of [cyrs](https://github.com/phall1/cyrs), a front end for Cypher and GQL.

Licensed under Apache-2.0 or MIT, as you prefer.
