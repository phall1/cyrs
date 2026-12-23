// The worker that `cyrs-lsp` runs in. It is a classic worker because not
// every browser takes wasm-bindgen's module output in a worker.
importScripts("./pkg-lsp/cyrs_lsp.js");

// Messages that arrive before the server listens.
const early = [];
self.onmessage = (event) => early.push(event);

wasm_bindgen("./pkg-lsp/cyrs_lsp_bg.wasm").then(() => {
    wasm_bindgen.start_lsp();
    early.forEach((event) => self.onmessage(event));
});
