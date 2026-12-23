# cyrs-agent

JSON in, JSON out: parse, check, format, complete, hover, rewrite, plan and
explain. As a program it reads one request per line; as a library it is what
the C, Python and WebAssembly bindings wrap.

```console
$ echo '{"op": "check", "text": "MATCH (n) RETURN m"}' | cypher-agent
{"proto_version":2,"op":"check","diagnostics":[{"code":"E1001","message":"unresolved variable `m`",…}]}
```

[The crate documentation](https://docs.rs/cyrs-agent) lists every operation.

Part of [cyrs](https://github.com/phall1/cyrs), a front end for Cypher and GQL.

Licensed under Apache-2.0 or MIT, as you prefer.
