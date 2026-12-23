#
# GQL ISO/IEC 39075:2024 conformance bootstrap — cyrs cy-inah
#
# Source: ISO/IEC 39075:2024 §16.7 (path pattern expression — edge
# pattern).  `edgePattern` resolves to either `fullEdgePattern` (the
# bracketed forms `-[…]->`, `<-[…]-`, `-[…]-`) or `abbreviatedEdgePattern`
# (the bracketless forms `-->`, `<--`, `--`).  Each direction variant is
# a distinct production; these scenarios pin the parser-accepted shapes.
#

#encoding: utf-8

Feature: EdgePattern1 - edgePattern direction variants (ISO §16.7)

  # ISO/IEC 39075:2024 §16.7 — full edge, right-pointing, typed + named.
  Scenario: [1] Right-pointing full edge with type and variable
    Given an empty graph
    When executing query:
      """
      MATCH (a)-[r:KNOWS]->(b)
      RETURN r
      """
    Then no side effects

  # ISO/IEC 39075:2024 §16.7 — full edge, left-pointing.
  Scenario: [2] Left-pointing full edge with type and variable
    Given an empty graph
    When executing query:
      """
      MATCH (a)<-[r:KNOWS]-(b)
      RETURN r
      """
    Then no side effects

  # ISO/IEC 39075:2024 §16.7 — full edge, undirected.
  Scenario: [3] Undirected full edge with type and variable
    Given an empty graph
    When executing query:
      """
      MATCH (a)-[r:KNOWS]-(b)
      RETURN r
      """
    Then no side effects

  # ISO/IEC 39075:2024 §16.7 — abbreviated (bracketless) right edge.
  Scenario: [4] Abbreviated right-pointing edge
    Given an empty graph
    When executing query:
      """
      MATCH (a)-->(b)
      RETURN a, b
      """
    Then no side effects

  # ISO/IEC 39075:2024 §16.7 — abbreviated (bracketless) left edge.
  Scenario: [5] Abbreviated left-pointing edge
    Given an empty graph
    When executing query:
      """
      MATCH (a)<--(b)
      RETURN a, b
      """
    Then no side effects

  # ISO/IEC 39075:2024 §16.7 — abbreviated (bracketless) undirected edge.
  Scenario: [6] Abbreviated undirected edge
    Given an empty graph
    When executing query:
      """
      MATCH (a)--(b)
      RETURN a, b
      """
    Then no side effects

  # ISO/IEC 39075:2024 §16.7 — full edge, untyped, anonymous variable.
  Scenario: [7] Full edge with empty filler
    Given an empty graph
    When executing query:
      """
      MATCH (a)-[]->(b)
      RETURN a, b
      """
    Then no side effects

  # ISO/IEC 39075:2024 §16.7 — full edge, unlabeled, with variable.
  Scenario: [8] Full edge with variable but no label
    Given an empty graph
    When executing query:
      """
      MATCH (a)-[r]->(b)
      RETURN r
      """
    Then no side effects

  # ISO/IEC 39075:2024 §16.7 — full edge with type AND property map.
  Scenario: [9] Right edge with type and property map
    Given an empty graph
    When executing query:
      """
      MATCH (a)-[r:KNOWS {since: 2020}]->(b)
      RETURN r
      """
    Then no side effects
