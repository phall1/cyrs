"""The wheel as a user sees it. Run after ``maturin develop``."""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor

import pytest

import cypher

SCHEMA = '[[label]]\nname = "Person"\n'


@pytest.fixture
def db() -> cypher.CypherDatabase:
    return cypher.CypherDatabase()


def test_check(db: cypher.CypherDatabase) -> None:
    assert db.check("MATCH (n) RETURN n") == []
    [found] = db.check("MATCH (n)\nRETURN 'é', x")
    assert (found.code, found.severity) == ("E1001", "error")
    assert found.range == (1, 13, 1, 14)
    assert "x" in found.message
    assert db.check("MATCH (n) FILTER n.x = 1 RETURN n") == []
    assert db.check("MATCH (n) FILTER n.x = 1 RETURN n", dialect="open_cypher_v9") != []


def test_lints_have_fixes(db: cypher.CypherDatabase) -> None:
    text = "MATCH (a:A)-->(b:B)-->(c:C)-->(d:D)-->(e:E)-->(f:F) RETURN *"
    [found] = db.check(text, lints=True)
    [fix] = found.fixes
    rewritten = db.rewrite(text, [fix.id, "nonsense"])
    assert rewritten["resulting_text"].endswith("RETURN a, b, c, d, e, f")
    assert rewritten["applied_edits"][0]["range"] == (59, 60)
    assert rewritten["unknown_fix_ids"] == ["nonsense"]


def test_parse(db: cypher.CypherDatabase) -> None:
    assert db.parse("RETURN 1")["syntax_errors"] == []
    assert db.parse("RETURN 1")["cst_string"].startswith("SOURCE_FILE")
    assert len(db.parse("MATCH (n RETURN n")["syntax_errors"]) == 1


def test_editing(db: cypher.CypherDatabase) -> None:
    assert db.format("return 1") == "RETURN 1\n"
    assert db.format("not a query") == "not a query"
    assert db.hover("MATCH (n) RETURN n", 7)["range"] == (7, 8)
    items = db.complete("MATCH (n) RETURN ", 17)
    assert {"label": "n", "kind": "variable", "detail": "Node"} in items


def test_plan(db: cypher.CypherDatabase) -> None:
    assert db.plan("MATCH (n) RETURN n")["version"] == 2
    assert db.explain("MATCH (n) RETURN n").startswith("NodeScan n")
    with pytest.raises(ValueError):
        db.plan("RETURN x")


def test_schema(db: cypher.CypherDatabase) -> None:
    text = "MATCH (n:Robot) RETURN n"
    db.schema_set(SCHEMA)
    assert [found.code for found in db.check(text)] == ["E3001"]
    db.schema_clear()
    assert db.check(text) == []
    with pytest.raises(ValueError, match="schema"):
        db.schema_set("=")


def test_threads(db: cypher.CypherDatabase) -> None:
    with ThreadPoolExecutor(4) as pool:
        found = list(pool.map(lambda i: db.check(f"RETURN {i}, x{i}"), range(50)))
    assert [f"x{i}" in d.message for i, [d] in enumerate(found)] == [True] * 50
