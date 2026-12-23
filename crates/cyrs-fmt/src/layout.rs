//! Decides what goes between the tokens.
//!
//! The document is the tokens with a [`Gap`] before each. Every node of the
//! tree adds what it knows about the tokens in it, by their index: which gaps
//! are places to break, and where groups and indentation start and end.

use std::ops::Range;

use cyrs_syntax::{NodeOrToken, SyntaxKind as K, SyntaxNode, WalkEvent, lex};

use crate::KeywordCasing;
use crate::print::Piece;

pub(crate) fn layout<'a>(src: &'a str, root: &SyntaxNode, casing: KeywordCasing) -> Vec<Piece<'a>> {
    let mut layout = Layout {
        src,
        slots: Vec::with_capacity(src.len() / 4),
    };
    let tree = Tree(layout.collect(root));
    for node in &tree.0 {
        if !node.tokens.is_empty() {
            layout.node(&tree, node);
        }
    }
    layout.document(casing)
}

struct Layout<'a> {
    src: &'a str,
    /// The tokens, and at the end what follows the last one.
    slots: Vec<Slot>,
}

/// The nodes in source order, by index: what the layout needs of the syntax
/// tree, with tokens as indices of slots.
struct Tree(Vec<Node>);

struct Node {
    kind: K,
    parent: Option<usize>,
    tokens: Range<usize>,
    /// Without those that have no tokens.
    children: Vec<Child>,
}

struct Child {
    kind: K,
    tokens: Range<usize>,
    /// `None` for a token.
    node: Option<usize>,
}

#[derive(Debug, Clone)]
struct Token {
    kind: K,
    text: Range<usize>,
    /// The node it is in.
    parent: usize,
    parent_kind: K,
}

/// A token and what is around it.
struct Slot {
    token: Option<Token>,
    /// Comments before it.
    comments: Vec<Comment>,
    /// Line breaks right before it.
    newlines: usize,
    gap: Gap,
    /// Goes before the gap and the comments.
    lead: Vec<Piece<'static>>,
    /// Goes after them, right before the token.
    head: Vec<Piece<'static>>,
    /// Goes after the token, last first.
    tail: Vec<Piece<'static>>,
}

/// A comment, or text to be left alone together with the comments around it.
struct Comment {
    text: Range<usize>,
    is_line: bool,
    /// Line breaks before it.
    newlines: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gap {
    None,
    Space,
    /// A place to break: nothing or a space if it is not used.
    Soft,
    Line,
    Break,
}

impl<'a> Layout<'a> {
    /// Fills the slots, and returns the nodes.
    fn collect(&mut self, root: &SyntaxNode) -> Vec<Node> {
        let mut nodes: Vec<Node> = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        let mut comments: Vec<Comment> = Vec::new();
        let mut newlines = 0;
        // Between `cypher-fmt: off` and `on`, whose text is one comment.
        let mut off = false;
        for event in root.preorder_with_tokens() {
            match event {
                WalkEvent::Enter(NodeOrToken::Node(node)) => {
                    let parent = open.last().copied();
                    open.push(nodes.len());
                    nodes.push(Node {
                        kind: node.kind(),
                        parent,
                        tokens: self.slots.len()..0,
                        children: Vec::new(),
                    });
                }
                WalkEvent::Leave(NodeOrToken::Node(_)) => {
                    let id = open.pop().expect("a node is entered before it is left");
                    let node = &mut nodes[id];
                    node.tokens.end = self.slots.len();
                    let child = Child {
                        kind: node.kind,
                        tokens: node.tokens.clone(),
                        node: Some(id),
                    };
                    if let Some(parent) = node.parent
                        && !child.tokens.is_empty()
                    {
                        nodes[parent].children.push(child);
                    }
                }
                WalkEvent::Leave(NodeOrToken::Token(_)) => {}
                WalkEvent::Enter(NodeOrToken::Token(token)) => {
                    let kind = token.kind();
                    let text = Range::<usize>::from(token.text_range());
                    let is_line = kind == K::LINE_COMMENT;
                    let directive = directive(token.text());
                    if off {
                        let region = comments.last_mut().expect("`off` is a comment");
                        region.text.end = text.end;
                        off = directive != Some("on");
                    } else if is_line || kind == K::BLOCK_COMMENT {
                        off = directive == Some("off");
                        comments.push(Comment {
                            text,
                            is_line,
                            newlines: std::mem::take(&mut newlines),
                        });
                    } else if kind.is_trivia() {
                        newlines += line_ends(token.text());
                    } else {
                        let parent = *open.last().expect("a token is in a node");
                        let at = self.slots.len();
                        nodes[parent].children.push(Child {
                            kind,
                            tokens: at..at + 1,
                            node: None,
                        });
                        let token = Token {
                            kind,
                            text,
                            parent,
                            parent_kind: nodes[parent].kind,
                        };
                        self.slot(Some(token), &mut comments, &mut newlines);
                    }
                }
            }
        }
        self.slot(None, &mut comments, &mut newlines);
        nodes
    }

    fn slot(&mut self, token: Option<Token>, comments: &mut Vec<Comment>, newlines: &mut usize) {
        let last = self.slots.last().and_then(|slot| slot.token.as_ref());
        let gap = match (last, &token) {
            (Some(last), Some(next)) => match default_gap(last, next) {
                Gap::None if fuse(self.src, last, next) => Gap::Space,
                gap => gap,
            },
            _ => Gap::None,
        };
        self.slots.push(Slot {
            token,
            comments: std::mem::take(comments),
            newlines: std::mem::take(newlines),
            gap,
            lead: Vec::new(),
            head: Vec::new(),
            tail: Vec::new(),
        });
    }

    fn node(&mut self, tree: &Tree, node: &Node) {
        if starts_line(tree, node) {
            self.line(tree, node);
        }
        match node.kind {
            K::REL_LENGTH => {}
            K::CASE_EXPR => self.case(&node.children),
            K::BINARY_EXPR => self.chain(tree, node),
            _ => {
                self.brackets(tree, node);
                self.list(&node.children);
            }
        }
    }

    /// A clause starts a line, unless it is the first thing in its block.
    fn line(&mut self, tree: &Tree, node: &Node) {
        let first = node.tokens.start;
        let is_first = match first.checked_sub(1).map(|last| &self.slots[last].token) {
            Some(Some(last)) => last.kind == K::L_BRACE,
            _ => true,
        };
        if !is_first {
            let mut ancestors = std::iter::successors(tree.parent(node), |node| tree.parent(node));
            let block = ancestors.find_map(|node| self.block(tree, node));
            self.slots[first].gap = block.unwrap_or(Gap::Break);
        }
        if node.kind == K::MERGE_ACTION {
            self.slots[first].lead.push(Piece::Indent);
            self.end(node.tokens.end - 1, &[Piece::Dedent]);
        }
    }

    /// What is in brackets goes on lines of its own if it does not fit.
    fn brackets(&mut self, tree: &Tree, node: &Node) {
        let children = &node.children;
        if is_pattern(node.kind) {
            return;
        }
        let bracket = |kinds: [K; 3]| {
            let mut children = children.iter();
            children.position(|child| kinds.contains(&child.kind))
        };
        let (Some(from), Some(to)) = (
            bracket([K::L_PAREN, K::L_BRACK, K::L_BRACE]),
            bracket([K::R_PAREN, K::R_BRACK, K::R_BRACE]),
        ) else {
            return;
        };
        let (open, close) = (children[from].tokens.start, children[to].tokens.start);
        if open + 1 == close || tree.is_hugged(&children[from + 1..to]) {
            return;
        }
        let gap = self.block(tree, node).unwrap_or(Gap::Soft);
        self.slots[open].head.push(Piece::Open);
        self.slots[open].tail.insert(0, Piece::Indent);
        self.slots[open + 1].gap = gap;
        self.slots[close].lead.push(Piece::Dedent);
        self.slots[close].gap = gap;
        self.end(close, &[Piece::Close]);
        for child in &children[from..to] {
            self.after_comma(child);
        }
    }

    /// Items after a keyword go on lines of their own if they do not fit.
    fn list(&mut self, children: &[Child]) {
        let mut depth = 0;
        let mut commas = children.iter().enumerate().filter(|(_, child)| {
            match child.kind {
                K::L_PAREN | K::L_BRACK | K::L_BRACE => depth += 1,
                K::R_PAREN | K::R_BRACK | K::R_BRACE => depth -= 1,
                _ => {}
            }
            child.kind == K::COMMA && depth == 0
        });
        let Some((mut last, _)) = commas.next() else {
            return;
        };
        last = commas.last().map_or(last, |(at, _)| at);
        for child in &children[..=last] {
            self.after_comma(child);
        }
        let keywords = children
            .iter()
            .take_while(|child| child.kind.is_keyword())
            .count();
        let (Some(first), Some(last)) = (children.get(keywords), children.get(last + 1)) else {
            return;
        };
        let (first, last) = (first.tokens.start, last.tokens.end - 1);
        // Inside brackets, these do the same for the list.
        if self.slots[first].gap == Gap::Space {
            self.slots[first].gap = Gap::Line;
            self.slots[first].lead.extend([Piece::Open, Piece::Indent]);
            self.end(last, &[Piece::Dedent, Piece::Close]);
        }
    }

    fn after_comma(&mut self, child: &Child) {
        if child.kind == K::COMMA {
            self.slots[child.tokens.end].gap = Gap::Line;
        }
    }

    /// `a AND b AND c`, however long, is one group. The tree nests to the
    /// left, and the outermost node does the work for all.
    fn chain(&mut self, tree: &Tree, node: &Node) {
        let Some(kind) = connective(node).map(|token| token.kind) else {
            return;
        };
        let same = |node: &&Node| connective(node).is_some_and(|token| token.kind == kind);
        let parent = tree.parent(node);
        if parent.as_ref().is_some_and(same) {
            return;
        }
        let chain = std::iter::successors(Some(node), |node| tree.first_child(node).filter(same));
        let operators: Vec<_> = chain
            .filter_map(|node| Some(connective(node)?.tokens.start))
            .collect();
        let Some(&first) = operators.last() else {
            return;
        };
        for operator in operators {
            self.slots[operator].gap = Gap::Line;
        }
        let last = node.tokens.end - 1;
        self.slots[node.tokens.start].head.push(Piece::Open);
        if parent.is_some_and(|parent| parent.kind == K::PAREN_EXPR) {
            self.end(last, &[Piece::Close]);
        } else {
            self.slots[first].lead.push(Piece::Indent);
            self.end(last, &[Piece::Dedent, Piece::Close]);
        }
    }

    fn case(&mut self, children: &[Child]) {
        let is_arm = |child: &&Child| matches!(child.kind, K::CASE_WHEN_ARM | K::CASE_ELSE_ARM);
        let arms = children.iter().filter(is_arm);
        let arms: Vec<_> = arms.map(|arm| arm.tokens.start).collect();
        let (Some(case), Some(&first), Some(end)) =
            (children.first(), arms.first(), children.last())
        else {
            return;
        };
        let end = end.tokens.start;
        self.slots[case.tokens.start].head.push(Piece::Open);
        self.slots[first].lead.push(Piece::Indent);
        for arm in arms {
            self.slots[arm].gap = Gap::Line;
        }
        self.slots[end].lead.push(Piece::Dedent);
        self.slots[end].gap = Gap::Line;
        self.end(end, &[Piece::Close]);
    }

    /// What separates the clauses in the braces of `node`, if it is a block.
    fn block(&self, tree: &Tree, node: &Node) -> Option<Gap> {
        match node.kind {
            K::OPTIONAL_BLOCK => Some(Gap::Break),
            K::PROCEDURE_BLOCK => {
                let parent = tree.parent(node).map(|parent| parent.kind);
                let is_call = parent == Some(K::INLINE_CALL_CLAUSE);
                Some(if is_call { Gap::Break } else { Gap::Line })
            }
            K::EXISTS_SUBQUERY_EXPR => Some(Gap::Line),
            K::PATTERN_PREDICATE => {
                let first = self.slots[node.tokens.start].token.as_ref();
                first
                    .is_some_and(|token| token.kind == K::EXISTS_KW)
                    .then_some(Gap::Line)
            }
            _ => None,
        }
    }

    /// Adds pieces after a token. An inner node comes later but ends first.
    fn end(&mut self, token: usize, pieces: &[Piece<'static>]) {
        self.slots[token].tail.extend(pieces.iter().rev().cloned());
    }

    fn document(self, casing: KeywordCasing) -> Vec<Piece<'a>> {
        let mut out = Vec::with_capacity(3 * self.slots.len());
        let mut is_start = true;
        for slot in self.slots {
            out.extend(slot.lead);
            let closes = slot
                .token
                .as_ref()
                .is_some_and(|token| matches!(token.kind, K::R_PAREN | K::R_BRACK | K::R_BRACE));
            let mut gap = slot.gap;
            for Comment {
                text,
                is_line,
                newlines,
            } in slot.comments
            {
                let text = &self.src[text];
                match newlines {
                    _ if is_start => {}
                    0 if gap == Gap::Soft && !closes => out.push(Piece::Soft),
                    0 => out.push(Piece::Text(" ".into())),
                    _ => out.push(Piece::Break(newlines > 1)),
                }
                is_start = false;
                out.push(Piece::Text(
                    if is_line { text.trim_end() } else { text }.into(),
                ));
                gap = match gap {
                    _ if is_line => Gap::Break,
                    Gap::Soft | Gap::None if !closes => Gap::Space,
                    gap => gap,
                };
                if slot.newlines > 0 {
                    gap = Gap::Break;
                }
            }
            let Some(token) = slot.token else {
                if !is_start {
                    out.push(Piece::Break(false));
                }
                break;
            };
            match gap {
                _ if is_start => {}
                Gap::None => {}
                Gap::Space => out.push(Piece::Text(" ".into())),
                Gap::Soft => out.push(Piece::Soft),
                Gap::Line => out.push(Piece::Line),
                Gap::Break => out.push(Piece::Break(slot.newlines > 1)),
            }
            is_start = false;
            out.extend(slot.head);
            let text = &self.src[token.text];
            let is_keyword = token.kind.is_keyword();
            let is_not_upper = |c: char| !c.is_ascii_uppercase();
            out.push(Piece::Text(match casing {
                KeywordCasing::Upper if is_keyword && text.contains(is_not_upper) => {
                    text.to_uppercase().into()
                }
                KeywordCasing::Lower if is_keyword => text.to_lowercase().into(),
                _ => text.into(),
            }));
            out.extend(slot.tail.into_iter().rev());
        }
        out
    }
}

impl Tree {
    fn parent(&self, node: &Node) -> Option<&Node> {
        node.parent.map(|id| &self.0[id])
    }

    fn first_child(&self, node: &Node) -> Option<&Node> {
        let id = node.children.iter().find_map(|child| child.node)?;
        Some(&self.0[id])
    }

    /// `f({…})` and `[[…]]`: a single map or list brings its own brackets.
    fn is_hugged(&self, contents: &[Child]) -> bool {
        let [child] = contents else {
            return false;
        };
        match (child.kind, child.node) {
            (K::MAP_LITERAL | K::LIST_LITERAL, _) => true,
            (K::ARG_LIST, Some(id)) => self.is_hugged(&self.0[id].children),
            _ => false,
        }
    }
}

/// `\n`, `\r\n` or `\r`: a line comment ends at any of them.
fn line_ends(blank: &str) -> usize {
    let count = |end: &str| blank.matches(end).count();
    count("\n") + count("\r") - count("\r\n")
}

/// Whether two tokens would become others without the space between them.
fn fuse(src: &str, last: &Token, next: &Token) -> bool {
    if last.text.end == next.text.start {
        return false;
    }
    // `<- -/a/-` is two edges, and `<--/a/-` is not.
    let ends_edge = matches!(last.kind, K::MINUS | K::ARROW_L | K::TILDE);
    let starts_edge = matches!(next.parent_kind, K::REL_PATTERN | K::SIMPLIFIED_PATH);
    if ends_edge && starts_edge && last.parent != next.parent {
        return true;
    }
    let both = [&src[last.text.clone()], &src[next.text.clone()]].concat();
    let first = lex(&both)
        .tokens
        .first()
        .map(|token| usize::from(token.range.len()));
    first != Some(last.text.len())
}

/// `on` or `off`, in a comment that says so.
fn directive(comment: &str) -> Option<&str> {
    let text = comment.strip_prefix("//")?.trim();
    Some(text.strip_prefix("cypher-fmt:")?.trim())
}

fn starts_line(tree: &Tree, node: &Node) -> bool {
    let parent = tree.parent(node).map(|parent| parent.kind);
    match node.kind {
        K::WHERE_CLAUSE => !parent.is_some_and(is_pattern),
        K::SET_CLAUSE => parent != Some(K::MERGE_ACTION),
        K::MATCH_CLAUSE => parent != Some(K::SELECT_SOURCE),
        K::OPTIONAL_MATCH_CLAUSE
        | K::WITH_CLAUSE
        | K::RETURN_CLAUSE
        | K::CREATE_CLAUSE
        | K::MERGE_CLAUSE
        | K::MERGE_ACTION
        | K::REMOVE_CLAUSE
        | K::DELETE_CLAUSE
        | K::UNWIND_CLAUSE
        | K::CALL_CLAUSE
        | K::OPTIONAL_CALL_CLAUSE
        | K::INLINE_CALL_CLAUSE
        | K::OPTIONAL_BLOCK
        | K::UNION_TAIL
        | K::NEXT_TAIL
        | K::AT_SCHEMA_CLAUSE
        | K::BINDING_DEF
        | K::USE_CLAUSE
        | K::LET_CLAUSE
        | K::FOR_CLAUSE
        | K::FILTER_CLAUSE
        | K::INSERT_CLAUSE
        | K::FINISH_CLAUSE
        | K::PAGE_CLAUSE
        | K::SELECT_CLAUSE
        | K::SELECT_SOURCE
        | K::KEEP_CLAUSE
        | K::HAVING_CLAUSE
        | K::GROUP_BY
        | K::ORDER_BY
        | K::SKIP_SUBCLAUSE
        | K::LIMIT_SUBCLAUSE => parent != Some(K::PAGE_CLAUSE),
        _ => false,
    }
}

/// Brackets here are part of a drawing.
fn is_pattern(kind: K) -> bool {
    matches!(
        kind,
        K::NODE_PATTERN
            | K::REL_PATTERN
            | K::REL_DETAIL
            | K::PAREN_PATH
            | K::SCOPE_CLAUSE
            | K::EDGE_TYPE
            | K::GRAPH_TYPE_ELEMENT
            | K::LABEL_PAREN_EXPR
    ) || is_simplified(kind)
}

fn is_simplified(kind: K) -> bool {
    matches!(
        kind,
        K::SIMPLIFIED_PATH
            | K::SIMPLIFIED_ALTERNATION
            | K::SIMPLIFIED_CONCAT
            | K::SIMPLIFIED_CONJUNCTION
            | K::SIMPLIFIED_QUANTIFIED
            | K::SIMPLIFIED_DIRECTED
            | K::SIMPLIFIED_NEGATION
            | K::SIMPLIFIED_PAREN
    )
}

/// The `AND`, `OR` or `XOR` of an expression.
fn connective(node: &Node) -> Option<&Child> {
    let is_connective = |child: &&Child| matches!(child.kind, K::AND_KW | K::OR_KW | K::XOR_KW);
    let is_binary = node.kind == K::BINARY_EXPR;
    is_binary.then(|| node.children.iter().find(is_connective))?
}

/// The gap between two tokens, as far as they and their parents tell.
fn default_gap(last: &Token, next: &Token) -> Gap {
    let (last, last_in) = (last.kind, last.parent_kind);
    let (next, next_in) = (next.kind, next.parent_kind);
    // Whether a token is part of a drawing, path or label, which has no spaces.
    let is_tight = |kind: K, parent: K| match kind {
        K::MINUS | K::TILDE | K::ARROW_L | K::ARROW_R | K::LT | K::GT | K::SLASH | K::PLUS => {
            !matches!(parent, K::BINARY_EXPR | K::UNARY_EXPR)
        }
        K::PIPE | K::AMP => {
            is_simplified(parent)
                || matches!(
                    parent,
                    K::LABEL_EXPR
                        | K::REL_TYPE_EXPR
                        | K::LABEL_DISJUNCTION_EXPR
                        | K::LABEL_CONJUNCTION_EXPR
                )
        }
        _ => false,
    };
    let is_name = |kind| matches!(kind, K::IDENT | K::QUOTED_IDENT);
    match (last, next) {
        (K::SEMI, _) => Gap::Break,
        (K::L_PAREN | K::L_BRACK | K::L_BRACE, _)
        | (_, K::R_PAREN | K::R_BRACK | K::R_BRACE | K::COMMA | K::SEMI) => Gap::None,
        _ if next_in == K::REL_LENGTH => Gap::None,
        (K::MINUS | K::PLUS, _) if last_in == K::UNARY_EXPR => Gap::None,
        (_, K::DOUBLE_COLON) | (K::DOUBLE_COLON, _) => match K::TYPE_CAST_EXPR {
            cast if cast == last_in || cast == next_in => Gap::None,
            _ => Gap::Space,
        },
        (K::COLON, _) => match last_in {
            K::MAP_LITERAL | K::PROPERTY_MAP | K::MAP_PROJECTION_ITEM => Gap::Space,
            _ => Gap::None,
        },
        (K::DOT | K::DOT_DOT | K::BANG, _) => Gap::None,
        (last, _) if last.is_keyword() => match (next, next_in) {
            (
                K::L_PAREN,
                K::FUNCTION_CALL
                | K::CAST_EXPR
                | K::LIST_PREDICATE_EXPR
                | K::SHORTEST_PATH_PATTERN
                | K::PATTERN_PREDICATE
                | K::ENDPOINT_PREDICATE
                | K::TYPE_NAME,
            )
            | (K::LT, K::LIST_TYPE) => Gap::None,
            _ => Gap::Space,
        },
        (_, next) if next.is_keyword() => Gap::Space,
        (_, K::DOT | K::DOT_DOT | K::COLON) => Gap::None,
        (K::EQ | K::COMMA, _) => Gap::Space,
        (last, _) if is_tight(last, last_in) => Gap::None,
        (_, next) if is_tight(next, next_in) => Gap::None,
        (last, K::L_PAREN) if is_name(last) => Gap::None,
        (K::R_PAREN, K::L_PAREN) => Gap::None,
        (_, K::L_PAREN) if last_in == K::REL_LENGTH => Gap::None,
        (_, K::L_BRACK) if matches!(next_in, K::INDEX_EXPR | K::SLICE_EXPR | K::SUBSCRIPT_EXPR) => {
            Gap::None
        }
        _ => Gap::Space,
    }
}
