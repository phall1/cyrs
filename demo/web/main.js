// A Monaco editor on the cyrs language server, which runs in a worker and
// speaks LSP over `postMessage` (spec 0004 §7). See README.md.

const URI = "file:///demo.cypher";
const EXAMPLE = `MATCH (p:Person)-[:KNOWS]->(f)
WHERE p.name = $name
RETURN f.name AS friend, q
`;
const status = document.getElementById("status");

/** Starts the server. Its diagnostics go to `onDiagnostics`. */
async function connect(onDiagnostics) {
    const worker = new Worker("./worker.js");
    const pending = new Map();
    let lastId = 0;
    const post = (message) => worker.postMessage(JSON.stringify({ jsonrpc: "2.0", ...message }));
    worker.onmessage = ({ data }) => {
        const { id, method, params, result, error } = JSON.parse(data);
        if (method === "textDocument/publishDiagnostics") onDiagnostics(params.diagnostics);
        const settle = pending.get(id);
        pending.delete(id);
        if (error) settle?.reject(new Error(error.message));
        else settle?.resolve(result);
    };
    const server = {
        notify: (method, params) => post({ method, params }),
        request: (method, params) =>
            new Promise((resolve, reject) => {
                worker.onerror = (event) => reject(new Error(event.message));
                pending.set(++lastId, { resolve, reject });
                post({ id: lastId, method, params });
            }),
    };
    await server.request("initialize", { capabilities: {} });
    server.notify("initialized", {});
    return server;
}

/** LSP counts lines and columns from 0, Monaco from 1. */
const toRange = ({ start, end }) =>
    new monaco.Range(start.line + 1, start.character + 1, end.line + 1, end.character + 1);
const toPosition = ({ lineNumber, column }) => ({ line: lineNumber - 1, character: column - 1 });

require.config({ paths: { vs: "https://unpkg.com/monaco-editor@0.52.2/min/vs" } });
require(["vs/editor/editor.main"], async () => {
    monaco.languages.register({ id: "cypher" });
    const editor = monaco.editor.create(document.getElementById("editor"), {
        value: EXAMPLE,
        language: "cypher",
        theme: "vs-dark",
        automaticLayout: true,
        minimap: { enabled: false },
    });
    const model = editor.getModel();
    const { Error: error, Warning: warning, Info: info, Hint: hint } = monaco.MarkerSeverity;
    const showDiagnostics = (diagnostics) => {
        const markers = diagnostics.map(({ range, message, code, severity }) => {
            const { startLineNumber, startColumn, endLineNumber, endColumn } = toRange(range);
            const level = [error, warning, info, hint][severity - 1];
            return { startLineNumber, startColumn, endLineNumber, endColumn, message, code, severity: level };
        });
        monaco.editor.setModelMarkers(model, "cyrs", markers);
        status.textContent = `${markers.length} problem(s)`;
    };

    try {
        const server = await connect(showDiagnostics);
        const textDocument = { uri: URI, languageId: "cypher", version: 1, text: model.getValue() };
        server.notify("textDocument/didOpen", { textDocument });
        model.onDidChangeContent(() => {
            server.notify("textDocument/didChange", {
                textDocument: { uri: URI, version: model.getVersionId() },
                contentChanges: [{ text: model.getValue() }],
            });
        });
        monaco.languages.registerHoverProvider("cypher", {
            async provideHover(_model, position) {
                const params = { textDocument: { uri: URI }, position: toPosition(position) };
                const hover = await server.request("textDocument/hover", params);
                return hover && { contents: [{ value: hover.contents.value }] };
            },
        });
    } catch (problem) {
        status.textContent = `${problem.message}\nBuild the server first: cargo xtask wasm`;
    }
});
