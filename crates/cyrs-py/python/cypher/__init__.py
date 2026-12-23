"""Checks, formats, completes and plans Cypher and GQL queries.

>>> import cypher
>>> db = cypher.CypherDatabase()
>>> [d.code for d in db.check("RETURN x")]
['E1001']

``dialect`` is ``"gql_aligned"``, the default, or ``"open_cypher_v9"``.
Offsets count bytes of UTF-8. A request that cannot be answered, such as the
plan of a query with errors, raises :class:`ValueError`.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from typing import Any, Dict, List, Sequence, Tuple, TypedDict

from cypher._cypher import PROTO_VERSION, Session

__all__ = [
    "PROTO_VERSION",
    "CompletionItem",
    "CypherDatabase",
    "Diagnostic",
    "EditRecord",
    "Fix",
    "HoverResult",
    "ParseResult",
    "RewriteResult",
]

DEFAULT_DIALECT = "gql_aligned"


class _Named(TypedDict):
    label: str
    kind: str


class CompletionItem(_Named, total=False):
    """``kind`` is ``"keyword"``, ``"label"``, ``"relationship_type"``,
    ``"parameter"``, ``"property"``, ``"variable"`` or ``"function"``. There
    may be more in the future. ``detail`` is a type or a signature."""

    detail: str


class ParseResult(TypedDict):
    cst_string: str
    syntax_errors: List[str]


class HoverResult(TypedDict):
    """``markdown`` is empty if there is nothing to say."""

    markdown: str
    range: Tuple[int, int]


class EditRecord(TypedDict):
    fix_id: str
    range: Tuple[int, int]
    replacement: str


class RewriteResult(TypedDict):
    applied_edits: List[EditRecord]
    resulting_text: str
    unknown_fix_ids: List[str]


@dataclass(frozen=True)
class Fix:
    """A suggested change; pass its ``id`` to :meth:`CypherDatabase.rewrite`."""

    id: str
    title: str


@dataclass(frozen=True)
class Diagnostic:
    """Something wrong with a query. ``severity`` is ``"error"``,
    ``"warning"``, ``"note"`` or ``"help"``. ``range`` is the first line and
    column and the last, all from 0; columns count bytes."""

    code: str
    severity: str
    message: str
    range: Tuple[int, int, int, int]
    notes: Tuple[str, ...] = ()
    fixes: Tuple[Fix, ...] = ()


class CypherDatabase:
    """A session. It keeps its schema, and can be shared by threads."""

    def __init__(self) -> None:
        self._session = Session()

    def _ask(self, op: str, **fields: Any) -> Dict[str, Any]:
        request = {"op": op, "proto_version": PROTO_VERSION, **fields}
        response: Dict[str, Any] = json.loads(self._session.respond(json.dumps(request)))
        if response["op"] == "error":
            raise ValueError(response["message"])
        return response

    def parse(self, text: str, dialect: str = DEFAULT_DIALECT) -> ParseResult:
        """The syntax tree, and the messages of the syntax errors."""
        response = self._ask("parse", text=text, dialect=dialect)
        return {
            "cst_string": response["cst_string"],
            "syntax_errors": response["syntax_errors"],
        }

    def check(
        self, text: str, dialect: str = DEFAULT_DIALECT, lints: bool = False
    ) -> List[Diagnostic]:
        """Everything wrong with a query, and with ``lints`` what is bad style."""
        response = self._ask("check", text=text, dialect=dialect, lints=lints)
        source = text.encode()

        def position(offset: int) -> Tuple[int, int]:
            before = source[:offset]
            return before.count(b"\n"), offset - (before.rfind(b"\n") + 1)

        return [
            Diagnostic(
                code=found["code"],
                severity=found["severity"],
                message=found["message"],
                range=(
                    *position(found["primary"]["range"][0]),
                    *position(found["primary"]["range"][1]),
                ),
                notes=tuple(found["notes"]),
                fixes=tuple(Fix(fix["id"], fix["title"]) for fix in found["fixes"]),
            )
            for found in response["diagnostics"]
        ]

    def complete(
        self, text: str, offset: int, dialect: str = DEFAULT_DIALECT
    ) -> List[CompletionItem]:
        """What could be typed at ``offset``."""
        items: List[CompletionItem] = self._ask(
            "complete", text=text, offset=offset, dialect=dialect
        )["items"]
        return items

    def hover(self, text: str, offset: int, dialect: str = DEFAULT_DIALECT) -> HoverResult:
        """What is at ``offset``."""
        response = self._ask("hover", text=text, offset=offset, dialect=dialect)
        start, end = response["range"]
        return {"markdown": response["markdown"], "range": (start, end)}

    def format(self, text: str) -> str:
        """The formatted text, or ``text`` itself if it does not parse."""
        try:
            formatted: str = self._ask("format", text=text)["formatted"]
        except ValueError:
            return text
        return formatted

    def rewrite(
        self, text: str, fix_ids: Sequence[str], dialect: str = DEFAULT_DIALECT
    ) -> RewriteResult:
        """Applies the fixes with these ids."""
        response = self._ask("rewrite", text=text, fix_ids=list(fix_ids), dialect=dialect)
        return {
            "applied_edits": [
                {
                    "fix_id": edit["fix_id"],
                    "range": (edit["range"][0], edit["range"][1]),
                    "replacement": edit["replacement"],
                }
                for edit in response["applied_edits"]
            ],
            "resulting_text": response["resulting_text"],
            "unknown_fix_ids": response["unknown_fix_ids"],
        }

    def plan(self, text: str, dialect: str = DEFAULT_DIALECT) -> Dict[str, Any]:
        """The plan, as in the plan format's JSON."""
        plan: Dict[str, Any] = self._ask("plan", text=text, dialect=dialect)["plan_json"]
        return plan

    def explain(self, text: str, dialect: str = DEFAULT_DIALECT) -> str:
        """The plan in words."""
        markdown: str = self._ask("explain", text=text, dialect=dialect)["markdown"]
        return markdown

    def schema_set(self, toml: str) -> None:
        """Checks later queries against a schema, given as a schema file's text."""
        self._ask("schema_set", schema_toml=toml)

    def schema_clear(self) -> None:
        """Forgets the schema."""
        self._ask("schema_clear")
