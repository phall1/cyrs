# Calling cyrs from other languages

The same request from Go (cgo) and from Node (koffi), through the C interface
of [`cyrs-ffi`](../../crates/cyrs-ffi/README.md):

```sh
cargo build -p cyrs-ffi --release
(cd demo/ffi/go && go run .)
(cd demo/ffi/node && npm install && npm start)
```

Both print `E1001 unresolved variable`, with the name of the variable.
