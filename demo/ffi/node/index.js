// Checks a query through the C interface of cyrs. See ../README.md.
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import koffi from "koffi";

const file = { darwin: "libcyrs_ffi.dylib", win32: "cyrs_ffi.dll" }[process.platform] ?? "libcyrs_ffi.so";
const lib = koffi.load(fileURLToPath(new URL(`../../../target/release/${file}`, import.meta.url)));

const free = lib.func("void cypher_string_free(void *string)");
// Copies the response, then frees it.
const Response = koffi.disposable("Response", "str", free);
const newSession = lib.func("cypher_session_new", "void *", []);
const freeSession = lib.func("cypher_session_free", "void", ["void *"]);
const request = lib.func("cypher_request", Response, ["void *", "str", "size_t"]);

function ask(session, body) {
  const text = JSON.stringify(body);
  const answer = JSON.parse(request(session, text, Buffer.byteLength(text)));
  if (answer.op === "error") throw new Error(answer.message);
  return answer;
}

const session = newSession();
const { diagnostics } = ask(session, { op: "check", text: "MATCH (n) RETURN m" });
for (const { code, message } of diagnostics) console.log(code, message);
freeSession(session);
assert.equal(diagnostics.length, 1);
