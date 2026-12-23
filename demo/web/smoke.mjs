// Runs the two wasm bundles that `cargo xtask wasm` built, in Node.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import vm from "node:vm";

const file = (path) => new URL(path, import.meta.url);

// The agent API.
const pkg = "../../crates/cyrs-wasm/pkg";
const { initSync, CypherDatabase } = await import(file(`${pkg}/cyrs_wasm.js`));
initSync({ module: await readFile(file(`${pkg}/cyrs_wasm_bg.wasm`)) });
const db = new CypherDatabase();
const checked = db.check("MATCH (n) RETURN m");
assert.equal(checked.proto_version, CypherDatabase.protoVersion());
assert.deepEqual(checked.diagnostics.map((d) => d.code), ["E1001"]);
assert.equal(db.format("match (n) return n"), "MATCH (n)\nRETURN n\n");
assert.equal(db.explain("MATCH (n) RETURN n").markdown, "NodeScan n\nProject n\nReturn n\n");
assert.equal(db.request({ op: "nonsense" }).op, "error");

// The language server, in what it takes for a worker.
const replies = [];
const scope = {};
Object.assign(scope, {
  DedicatedWorkerGlobalScope: class { static [Symbol.hasInstance]() { return true; } },
  WebAssembly, TextDecoder, TextEncoder, FinalizationRegistry,
  console, performance, self: scope,
  postMessage: (reply) => replies.push(JSON.parse(reply)),
});
vm.createContext(scope);
vm.runInContext(await readFile(file("pkg-lsp/cyrs_lsp.js"), "utf8") + "\nself.lsp = wasm_bindgen;", scope);
// An object of that context, which is what the bindings check for.
const options = vm.runInContext("({})", scope);
options.module = await readFile(file("pkg-lsp/cyrs_lsp_bg.wasm"));
scope.lsp.initSync(options);
scope.lsp.start_lsp();
const send = (message) => scope.onmessage({ data: JSON.stringify({ jsonrpc: "2.0", ...message }) });
send({ id: 1, method: "initialize", params: { capabilities: {} } });
assert.ok(replies.shift().result.capabilities.hoverProvider);
send({ method: "initialized", params: {} });
const textDocument = { uri: "file:///q.cypher", languageId: "cypher", version: 1, text: "MATCH (n) RETURN m" };
send({ method: "textDocument/didOpen", params: { textDocument } });
const published = replies.find((reply) => reply.method === "textDocument/publishDiagnostics");
assert.deepEqual(published.params.diagnostics.map((d) => d.code), ["E1001"]);
console.log("both wasm bundles work");
