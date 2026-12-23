// The plans below are this commit's compiler, for the two example queries.
// Once site/pkg loads, editing calls that compiler. A failed load leaves the
// recorded plans. Nothing here is a second parser.

const GRAPH = `MATCH (a:Person {name: $name})
-[k:KNOWS WHERE k.since > 2000]->(b)
WHERE b.age > a.age
RETURN b.name AS name`;

const XOR = `MATCH (n)
RETURN n.a OR n.b XOR n.c AS a`;

const GRAPH_PLAN = `NodeScan a :Person
Filter a.name = $name
Expand (a)-[k :KNOWS]->(b)
Filter k.since > 2000
Filter b.age > a.age
Project b.name AS name
Return name`;

const PLANS = {
  [GRAPH]: {
    gql_aligned: { plan: GRAPH_PLAN },
    open_cypher_v9: { plan: GRAPH_PLAN },
  },
  [XOR]: {
    gql_aligned: {
      plan: `NodeScan n
Project (n.a OR n.b) XOR n.c AS a
Return a`,
      diagnostics: [
        {
          code: "E4025",
          severity: "warning",
          message:
            "GQL reads this as `(a OR b) XOR c`, and openCypher as `a OR (b XOR c)`; add parentheses",
        },
      ],
    },
    open_cypher_v9: {
      plan: `NodeScan n
Project n.a OR (n.b XOR n.c) AS a
Return a`,
    },
  },
};

const NOTES = {
  [GRAPH]: "openCypher 9 plans this query the same way.",
  [XOR]: "",
};

const query = document.getElementById("query");
const out = document.getElementById("out");
const diags = document.getElementById("diags");
const note = document.getElementById("note");
const loadNote = document.getElementById("load-note");

let dialect = "gql_aligned";
let view = "plan";
let db = null;
let timer = 0;

function paintPlan(text) {
  out.hidden = false;
  out.classList.remove("scroll");
  out.replaceChildren();
  const lines = text.split("\n");
  for (const line of lines) {
    const row = document.createElement("span");
    const match = /^(\s*)(\S+)(.*)$/.exec(line);
    if (match) {
      row.append(match[1]);
      const op = document.createElement("span");
      op.className = "op";
      op.textContent = match[2];
      row.append(op, match[3]);
    } else if (line) {
      row.textContent = line;
    }
    row.append("\n");
    out.append(row);
  }
}

function paintPlain(text, scroll) {
  out.hidden = false;
  out.classList.toggle("scroll", scroll);
  out.textContent = text.endsWith("\n") ? text : `${text}\n`;
}

function paintDiags(list) {
  diags.replaceChildren();
  for (const item of list) {
    const row = document.createElement("p");
    row.className = `diag ${item.severity === "warning" ? "warning" : "error"}`;
    if (item.code) {
      const code = document.createElement("span");
      code.className = "code";
      code.textContent = item.code;
      row.append(code);
    }
    row.append(item.message || "");
    diags.append(row);
  }
}

function recorded(text) {
  return PLANS[text]?.[dialect] ?? null;
}

function showRecorded(text) {
  const found = recorded(text);
  if (!found) {
    paintPlain("Editing needs the compiler on this page.", false);
    paintDiags([]);
    note.textContent = "";
    return;
  }
  paintPlan(found.plan);
  paintDiags(found.diagnostics || []);
  note.textContent = NOTES[text] || "";
}

function render() {
  const text = query.value.replace(/\s+$/, "");
  note.textContent = NOTES[text] || "";
  if (view === "tree") {
    if (!db) {
      paintPlain("The tree loads with the compiler.", false);
      paintDiags([]);
      return;
    }
    const parsed = db.parse(text, dialect);
    if (parsed.op === "error") {
      out.hidden = true;
      paintDiags([{ severity: "error", message: parsed.message || "No tree." }]);
      return;
    }
    const errors = (parsed.syntax_errors || []).map((message) => ({
      severity: "error",
      message,
    }));
    paintPlain(parsed.cst_string || "", true);
    paintDiags(errors);
    return;
  }
  if (!db) {
    showRecorded(text);
    return;
  }
  const explained = db.explain(text, dialect);
  const checked = db.check(text, dialect, false);
  const found = Array.isArray(checked.diagnostics) ? checked.diagnostics : [];
  const errors = found.filter((item) => item.severity === "error");
  const warnings = found.filter((item) => item.severity !== "error");
  if (explained.op === "explain" && explained.markdown) {
    paintPlan(explained.markdown.replace(/\n$/, ""));
    paintDiags(warnings);
    return;
  }
  out.hidden = true;
  out.replaceChildren();
  if (errors.length) paintDiags(errors);
  else {
    out.hidden = false;
    paintPlain(explained.message || "No plan.", false);
    paintDiags([]);
  }
}

function schedule() {
  window.clearTimeout(timer);
  timer = window.setTimeout(render, 40);
}

for (const button of document.querySelectorAll("[data-dialect]")) {
  button.addEventListener("click", () => {
    dialect = button.dataset.dialect;
    for (const other of document.querySelectorAll("[data-dialect]")) {
      other.setAttribute("aria-pressed", other === button ? "true" : "false");
    }
    render();
  });
}

for (const button of document.querySelectorAll("[data-view]")) {
  button.addEventListener("click", () => {
    view = button.dataset.view;
    document.getElementById("out-label").textContent = view === "tree" ? "Tree" : "Plan";
    for (const other of document.querySelectorAll("[data-view]")) {
      other.setAttribute("aria-pressed", other === button ? "true" : "false");
    }
    render();
  });
}

for (const button of document.querySelectorAll("[data-example]")) {
  button.addEventListener("click", () => {
    query.value = button.dataset.example === "xor" ? XOR : GRAPH;
    for (const other of document.querySelectorAll("[data-example]")) {
      other.setAttribute("aria-pressed", other === button ? "true" : "false");
    }
    render();
  });
}

query.addEventListener("input", () => {
  for (const button of document.querySelectorAll("[data-example]")) {
    const expected = button.dataset.example === "xor" ? XOR : GRAPH;
    button.setAttribute("aria-pressed", query.value.replace(/\s+$/, "") === expected ? "true" : "false");
  }
  schedule();
});

render();

async function connect() {
  try {
    const mod = await import("./pkg/cyrs_wasm.js");
    await mod.default();
    db = new mod.CypherDatabase();
    query.readOnly = false;
    render();
  } catch {
    loadNote.hidden = false;
  }
}

connect();
