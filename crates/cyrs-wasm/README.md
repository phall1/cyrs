# cyrs-wasm

The front end in JavaScript, 510 kB compressed. `cargo xtask wasm` builds it
into `pkg/`; it needs `wasm-bindgen`, `wasm-opt`, `brotli` and Node.

```js
import init, { CypherDatabase } from "./pkg/cyrs_wasm.js";
await init();

const db = new CypherDatabase();
const { diagnostics } = db.check("MATCH (n) RETURN m");
```

Each method is an operation of
[`cyrs-agent`](https://docs.rs/cyrs-agent) and returns its response as an
object. **Offsets count bytes of UTF-8**, not the UTF-16 units of a JavaScript
string.

Part of [cyrs](https://github.com/phall1/cyrs), a front end for Cypher and GQL.

Licensed under Apache-2.0 or MIT, as you prefer.
