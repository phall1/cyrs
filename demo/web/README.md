# Playground

A page with the whole language server in it, as WebAssembly: 780 kB
compressed, no backend and no bundler. It shows diagnostics while you type and
types on hover.

```sh
cargo xtask wasm
npx serve demo/web
```

`smoke.mjs` runs that build in Node, as the nightly CI run does.
