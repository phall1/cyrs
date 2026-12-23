//! Catalog statements, object references and types.

use cyrs_syntax::{Element, Node, SyntaxKind as K, TextRange, Token};
use smol_str::SmolStr;

use super::Cx;
use super::expr::missing;
use crate::cst::{
    child, children, exprs, has, integer, is_name, name_of, names, param_text, tokens,
};
use crate::model::*;
use crate::types::*;

impl Cx {
    pub(super) fn catalog(&mut self, node: &Node<'_>) -> Option<Catalog> {
        let name = child(node, K::GRAPH_NAME)
            .map(|n| catalog_path(&n))
            .unwrap_or_default();
        let or_replace = has(node, K::REPLACE_KW);
        let conditional = has(node, K::EXISTS_KW);
        if or_replace && conditional {
            self.error(
                HirErrorKind::Invalid("OR REPLACE and IF NOT EXISTS exclude each other"),
                node.text_range(),
            );
        }
        Some(match node.kind() {
            K::CATALOG_CREATE_SCHEMA_STMT => {
                if or_replace {
                    self.error(
                        HirErrorKind::Invalid("a schema cannot be replaced"),
                        node.text_range(),
                    );
                }
                Catalog::CreateSchema {
                    name,
                    if_not_exists: conditional,
                }
            }
            K::CATALOG_CREATE_GRAPH_STMT => {
                let mut ty = child(node, K::GRAPH_TYPE_REF).map(|n| self.graph_type_ref(&n));
                let mut copy_of = None;
                for source in children(node, K::GRAPH_SOURCE) {
                    let object = self.object_child(&source);
                    if has(&source, K::LIKE_KW) {
                        ty = Some(GraphTypeSource::Like(object));
                    } else {
                        copy_of = Some(object);
                    }
                }
                Catalog::CreateGraph {
                    name,
                    or_replace,
                    if_not_exists: conditional,
                    ty: ty.unwrap_or(GraphTypeSource::Any),
                    copy_of,
                }
            }
            K::CATALOG_CREATE_GRAPH_TYPE_STMT => Catalog::CreateGraphType {
                name,
                or_replace,
                if_not_exists: conditional,
                source: self.graph_type_source(node),
            },
            K::CATALOG_DROP_STMT => Catalog::Drop {
                object: if has(node, K::SCHEMA_KW) {
                    CatalogObject::Schema
                } else if has(node, K::TYPE_KW) {
                    CatalogObject::GraphType
                } else {
                    CatalogObject::Graph
                },
                name,
                if_exists: conditional,
            },
            _ => return None,
        })
    }

    fn graph_type_ref(&mut self, node: &Node<'_>) -> GraphTypeSource {
        if let Some(body) = child(node, K::INLINE_GRAPH_TYPE) {
            GraphTypeSource::Inline(self.graph_type(&body))
        } else if let Some(path) = child(node, K::CATALOG_REF) {
            GraphTypeSource::Named(catalog_path(&path))
        } else {
            GraphTypeSource::Any
        }
    }

    fn graph_type_source(&mut self, node: &Node<'_>) -> GraphTypeSource {
        let Some(source) = child(node, K::GRAPH_SOURCE) else {
            return GraphTypeSource::Any;
        };
        if let Some(body) = child(&source, K::INLINE_GRAPH_TYPE) {
            return GraphTypeSource::Inline(self.graph_type(&body));
        }
        if has(&source, K::LIKE_KW) {
            return GraphTypeSource::Like(self.object_child(&source));
        }
        if let Some(path) = child(&source, K::CATALOG_REF) {
            return GraphTypeSource::Named(catalog_path(&path));
        }
        let message = "expected the name of a graph type";
        self.error(HirErrorKind::Invalid(message), source.text_range());
        GraphTypeSource::Any
    }

    // --- References -------------------------------------------------------------

    pub(super) fn object_child(&mut self, node: &Node<'_>) -> ObjectRef {
        let mut candidates = child(node, K::CATALOG_REF).into_iter().chain(exprs(node));
        match candidates.next() {
            Some(object) => self.object(&object),
            None => ObjectRef::Expr(Box::new(missing(node))),
        }
    }

    /// A path, unless its first name is a variable.
    pub(super) fn object(&mut self, node: &Node<'_>) -> ObjectRef {
        if node.kind() != K::CATALOG_REF {
            let value = self.expr(node);
            if matches!(value.kind, ExprKind::Literal(_)) {
                self.error(
                    HirErrorKind::Invalid("a constant is not a graph, table or schema"),
                    value.span,
                );
            }
            return ObjectRef::Expr(Box::new(value));
        }
        if let Some(value) = exprs(node).next() {
            return ObjectRef::Expr(Box::new(self.expr(&value)));
        }
        let path = catalog_path(node);
        let first = names(node).next();
        let variable = path.name.first().and_then(|name| self.lookup(name));
        if let (PathRoot::Default, true, Some(var), Some(token)) =
            (&path.root, path.directories.is_empty(), variable, first)
        {
            self.reference(var, token.text_range(), false);
            let mut value = Expr {
                kind: ExprKind::Var(var),
                span: token.text_range(),
            };
            for key in path.name.into_iter().skip(1) {
                value = Expr {
                    span: node.text_range(),
                    kind: ExprKind::Prop(Box::new(value), key),
                };
            }
            return ObjectRef::Expr(Box::new(value));
        }
        ObjectRef::Path(path)
    }

    // --- Types ---------------------------------------------------------------------

    /// The first type below a node.
    pub(super) fn type_child(&mut self, node: &Node<'_>) -> Option<TypeRef> {
        let ty = node.children().find(|n| is_type(n.kind()))?;
        Some(self.ty(&ty))
    }

    fn ty(&mut self, node: &Node<'_>) -> TypeRef {
        let words: Vec<_> = tokens(node).collect();
        let not_null = words
            .windows(2)
            .any(|w| w[0].kind() == K::NOT_KW && w[1].kind() == K::NULL_KW);
        let kind = match node.kind() {
            K::TYPE_NAME => type_of_words(node, &words),
            K::LIST_TYPE => {
                let element = self.type_child(node).map(Box::new);
                let max = words.iter().find(|t| t.kind() == K::INT_LITERAL);
                TypeKind::List(element, max.and_then(|t| integer(t.text())))
            }
            K::UNION_TYPE => {
                let mut types = Vec::new();
                for part in node.children().filter(|n| is_type(n.kind())) {
                    match self.ty(&part) {
                        // `A | B | C` nests to the left.
                        TypeRef {
                            kind: TypeKind::Union(parts),
                            not_null: false,
                        } => types.extend(parts),
                        ty => types.push(ty),
                    }
                }
                TypeKind::Union(types)
            }
            K::RECORD_TYPE => {
                TypeKind::Record(child(node, K::PROPERTY_TYPE_MAP).map(|n| self.fields(&n)))
            }
            K::TABLE_TYPE => {
                let fields = child(node, K::PROPERTY_TYPE_MAP).map(|n| self.fields(&n));
                TypeKind::Table(fields.unwrap_or_default())
            }
            K::GRAPH_TYPE => {
                let body = child(node, K::INLINE_GRAPH_TYPE).map(|n| self.graph_type(&n));
                TypeKind::Graph(body.map(Box::new))
            }
            K::EDGE_TYPE => {
                let edge = self.edge_type(node);
                let open = edge.name.is_none()
                    && edge.endpoints.is_none()
                    && edge.shape == ElementShape::default();
                TypeKind::Edge((!open).then(|| Box::new(edge)))
            }
            _ => {
                let ty = self.node_type(node);
                TypeKind::Node((ty != NodeType::default()).then(|| Box::new(ty)))
            }
        };
        TypeRef { kind, not_null }
    }

    fn fields(&mut self, node: &Node<'_>) -> Vec<Field> {
        let mut fields: Vec<Field> = Vec::new();
        for declaration in children(node, K::PROPERTY_TYPE_DECL) {
            let Some(key) = names(&declaration).next() else {
                continue;
            };
            let name = name_of(&key);
            if fields.iter().any(|f| f.name == name) {
                self.error(
                    HirErrorKind::DuplicateColumn(name.clone()),
                    key.text_range(),
                );
            }
            let ty = self.type_child(&declaration).unwrap_or(TypeRef {
                kind: TypeKind::Any,
                not_null: false,
            });
            fields.push(Field { name, ty });
        }
        fields
    }

    fn graph_type(&mut self, node: &Node<'_>) -> GraphType {
        let mut out = GraphType::default();
        for element in node.children() {
            match element.kind() {
                K::NODE_TYPE | K::GRAPH_TYPE_ELEMENT => out.nodes.push(self.node_type(&element)),
                K::EDGE_TYPE => {
                    let edge = self.edge_type(&element);
                    self.check_endpoints(&edge, node, element.text_range());
                    out.edges.push(edge);
                }
                _ => {}
            }
        }
        out
    }

    /// A bare endpoint `(a)` names a node type of the same graph type,
    /// which may come later.
    fn check_endpoints(&mut self, edge: &EdgeType, body: &Node<'_>, at: TextRange) {
        let declared: Vec<NodeType> = body
            .children()
            .filter(|n| matches!(n.kind(), K::NODE_TYPE | K::GRAPH_TYPE_ELEMENT))
            .map(|n| NodeType {
                name: child(&n, K::NAME)
                    .and_then(|n| names(&n).next())
                    .map(|t| name_of(&t)),
                alias: node_alias(&n),
                shape: ElementShape::default(),
            })
            .collect();
        let ends = edge.endpoints.iter().flat_map(|(from, to)| [from, to]);
        for end in ends {
            let Some(alias) = &end.alias else { continue };
            let known = declared
                .iter()
                .any(|n| n.alias.as_ref() == Some(alias) || n.name.as_ref() == Some(alias));
            if end.shape == ElementShape::default() && !known {
                self.error(HirErrorKind::UnknownNodeType(alias.clone()), at);
            }
        }
    }

    fn node_type(&mut self, node: &Node<'_>) -> NodeType {
        let name = child(node, K::NAME)
            .filter(|n| after_as(node).is_none_or(|alias| alias.text_range() != n.text_range()));
        NodeType {
            name: name.and_then(|n| names(&n).next()).map(|t| name_of(&t)),
            alias: node_alias(node),
            shape: self.shape(node),
        }
    }

    fn edge_type(&mut self, node: &Node<'_>) -> EdgeType {
        let name = child(node, K::NAME).and_then(|n| names(&n).next());
        let pair = child(node, K::ENDPOINT_PAIR);
        let connector = pair.as_ref().unwrap_or(node);
        let mut ends = match &pair {
            Some(pair) => children(pair, K::NAME)
                .map(|n| NodeType {
                    alias: names(&n).next().map(|t| name_of(&t)),
                    ..NodeType::default()
                })
                .collect::<Vec<_>>(),
            None => children(node, K::GRAPH_TYPE_ELEMENT)
                .map(|n| self.node_type(&n))
                .collect(),
        };
        if has(connector, K::ARROW_L) {
            ends.reverse();
        }
        let mut ends = ends.into_iter();
        let directed = !has(connector, K::TILDE);
        let contradicts = if directed {
            K::UNDIRECTED_KW
        } else {
            K::DIRECTED_KW
        };
        // `(a TO b)`, like no endpoints at all, says nothing about it.
        let connected = !directed || has(connector, K::ARROW_R) || has(connector, K::ARROW_L);
        if connected && has(node, contradicts) {
            let message = "the arrow contradicts DIRECTED or UNDIRECTED";
            self.error(HirErrorKind::Invalid(message), node.text_range());
        }
        EdgeType {
            name: name.map(|t| name_of(&t)),
            shape: self.shape(node),
            directed: directed && !has(node, K::UNDIRECTED_KW),
            endpoints: ends.next().zip(ends.next()),
        }
    }

    fn shape(&mut self, node: &Node<'_>) -> ElementShape {
        let mut shape = ElementShape::default();
        let Some(filler) = child(node, K::TYPE_FILLER) else {
            return shape;
        };
        let implies = tokens(&filler).find(|t| matches!(t.kind(), K::IMPLIES_KW | K::FAT_ARROW));
        let implies = implies.map(|t| t.text_range().start());
        shape.key_labels = implies.map(|_| Vec::new());
        for phrase in children(&filler, K::LABEL_EXPR) {
            let labels = super::clause::label_names(&phrase);
            if implies.is_some_and(|at| phrase.text_range().start() < at) {
                shape.key_labels = Some(labels);
            } else {
                shape.labels = labels;
            }
        }
        if let Some(fields) = child(&filler, K::PROPERTY_TYPE_MAP) {
            shape.properties = self.fields(&fields);
        }
        shape
    }
}

/// `(alias …)` or `… AS alias`
fn node_alias(node: &Node<'_>) -> Option<SmolStr> {
    let token = match after_as(node) {
        Some(name) => names(&name).next(),
        None => tokens(node)
            .skip_while(|t| t.kind() != K::L_PAREN)
            .nth(1)
            .filter(|t| is_name(t.kind())),
    };
    token.map(|t| name_of(&t))
}

/// The name after `AS`.
fn after_as<'t>(node: &Node<'t>) -> Option<Node<'t>> {
    let is = |e: &Element<'_>, test: fn(K) -> bool| e.as_token().is_some_and(|t| test(t.kind()));
    let mut elements = node.elements().filter(|e| !is(e, K::is_trivia));
    elements.find(|e| is(e, |kind| kind == K::AS_KW))?;
    elements.next()?.into_node().filter(|n| n.kind() == K::NAME)
}

fn is_type(kind: K) -> bool {
    matches!(
        kind,
        K::TYPE_NAME
            | K::LIST_TYPE
            | K::UNION_TYPE
            | K::RECORD_TYPE
            | K::NODE_TYPE
            | K::EDGE_TYPE
            | K::GRAPH_TYPE
            | K::TABLE_TYPE
            | K::GRAPH_TYPE_ELEMENT
    )
}

/// Predefined types (GQL §18.9), and Cypher's names for some of them.
fn named_type(name: &str, numbers: &[u32]) -> Option<TypeKind> {
    let (first, second) = (numbers.first().copied(), numbers.get(1).copied());
    // Without a number it is one, as in SQL.
    let fixed = Length {
        min: first.or(Some(1)),
        max: first.or(Some(1)),
    };
    // One number is the maximum, two are both bounds.
    let varying = match second {
        Some(_) => Length {
            min: first,
            max: second,
        },
        None => Length {
            min: None,
            max: first,
        },
    };
    let float = |bits| TypeKind::Float {
        bits,
        precision: first,
        scale: second,
    };
    Some(match name {
        "ANY" | "ANY VALUE" => TypeKind::Any,
        "ANY PROPERTY VALUE" | "PROPERTY VALUE" | "ANY PROPERTY" => TypeKind::AnyProperty,
        "NULL" => TypeKind::Null,
        "NOTHING" => TypeKind::Nothing,
        "BOOL" | "BOOLEAN" => TypeKind::Bool,
        "STRING" | "VARCHAR" => TypeKind::String(varying),
        "CHAR" => TypeKind::String(fixed),
        "BYTES" | "VARBINARY" => TypeKind::Bytes(varying),
        "BINARY" => TypeKind::Bytes(fixed),
        "DECIMAL" | "DEC" => TypeKind::Decimal {
            precision: first,
            scale: second,
        },
        "FLOAT" => float(None),
        "FLOAT16" => float(Some(16)),
        "FLOAT32" | "REAL" => float(Some(32)),
        "FLOAT64" | "DOUBLE" | "DOUBLE PRECISION" => float(Some(64)),
        "FLOAT128" => float(Some(128)),
        "FLOAT256" => float(Some(256)),
        "DATE" => TypeKind::Date,
        "TIME" => TypeKind::Time(None),
        "ZONED TIME" | "TIME WITH TIME ZONE" => TypeKind::Time(Some(true)),
        "LOCAL TIME" | "TIME WITHOUT TIME ZONE" | "LOCALTIME" => TypeKind::Time(Some(false)),
        "DATETIME" | "TIMESTAMP" => TypeKind::DateTime(None),
        "ZONED DATETIME" | "TIMESTAMP WITH TIME ZONE" => TypeKind::DateTime(Some(true)),
        "LOCAL DATETIME" | "TIMESTAMP WITHOUT TIME ZONE" | "LOCALDATETIME" => {
            TypeKind::DateTime(Some(false))
        }
        "PATH" => TypeKind::Path,
        "MAP" => TypeKind::Record(None),
        "NUMBER" | "NUM" => {
            let part = |kind| TypeRef {
                kind,
                not_null: false,
            };
            TypeKind::Union(vec![
                part(TypeKind::Int {
                    signed: true,
                    bits: None,
                    precision: None,
                }),
                part(float(None)),
            ])
        }
        _ => return integer_type(name, first),
    })
}

/// `INT64`, `UNSIGNED BIG INTEGER`, `USMALLINT`, …
fn integer_type(name: &str, precision: Option<u32>) -> Option<TypeKind> {
    let (signed, rest) = if let Some(rest) = name.strip_prefix("SIGNED ") {
        (true, rest)
    } else if let Some(rest) = name.strip_prefix("UNSIGNED ") {
        (false, rest)
    } else {
        match name.strip_prefix('U') {
            Some(rest) => (false, rest),
            None => (true, name),
        }
    };
    let bits = match rest {
        "SMALLINT" | "SMALL INTEGER" => Some(16),
        "BIGINT" | "BIG INTEGER" => Some(64),
        _ => {
            let digits = rest
                .strip_prefix("INTEGER")
                .or_else(|| rest.strip_prefix("INT"))?;
            match digits {
                "" => None,
                "8" | "16" | "32" | "64" | "128" | "256" => digits.parse().ok(),
                _ => return None,
            }
        }
    };
    Some(TypeKind::Int {
        signed,
        bits,
        precision,
    })
}

/// Read a path (GQL §17). See the parser's `reference_path` for its shape.
pub(super) fn catalog_path(node: &Node<'_>) -> CatalogPath {
    if let Some(inner) = child(node, K::CATALOG_REF) {
        return catalog_path(&inner);
    }
    let mut out = CatalogPath::default();
    let ups = tokens(node).filter(|t| t.kind() == K::DOT_DOT).count();
    let mut words = tokens(node).peekable();
    let segments = child(node, K::PATH_IDENT);
    if let Some(first) = words.peek() {
        let root = match first.kind() {
            K::DOT_DOT => Some(PathRoot::Up(u32::try_from(ups).unwrap_or(u32::MAX))),
            K::DOT | K::CURRENT_SCHEMA_KW => Some(PathRoot::CurrentSchema),
            K::HOME_SCHEMA_KW => Some(PathRoot::HomeSchema),
            K::SUBST_PARAM => Some(PathRoot::Parameter(param_text(first.text()))),
            K::HOME_GRAPH_KW | K::HOME_PROPERTY_GRAPH_KW => Some(PathRoot::HomeGraph),
            K::CURRENT_GRAPH_KW | K::CURRENT_PROPERTY_GRAPH_KW => Some(PathRoot::CurrentGraph),
            _ => None,
        };
        // `/a/b` begins with its segments.
        let leading_slash = segments
            .as_ref()
            .is_some_and(|s| s.text_range().start() <= first.text_range().start());
        if let Some(root) = root.filter(|_| !leading_slash) {
            out.root = root;
            words.next();
        }
    }
    if segments.is_some() && out.root == PathRoot::Default {
        out.root = PathRoot::Absolute;
    }
    out.name = words
        .filter(|t| is_name(t.kind()))
        .map(|t| name_of(&t))
        .collect();
    if let Some(segments) = segments {
        out.directories = names(&segments).map(|t| name_of(&t)).collect();
        if out.name.is_empty() {
            out.name.extend(out.directories.pop());
        }
    }
    out
}

fn type_of_words(node: &Node<'_>, words: &[Token<'_>]) -> TypeKind {
    let numbers: Vec<u32> = words
        .iter()
        .filter(|t| t.kind() == K::INT_LITERAL)
        .filter_map(|t| integer(t.text()))
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
        .collect();
    let name: Vec<_> = words
        .iter()
        .take_while(|t| t.kind() != K::L_PAREN)
        .map(|t| t.text().to_ascii_uppercase())
        .collect();
    let name = name.join(" ");
    let name = name.strip_suffix(" NOT NULL").unwrap_or(&name);
    if name == "DURATION" {
        let unit = child(node, K::DURATION_QUALIFIER).map(|n| {
            if has(&n, K::YEAR_KW) {
                DurationUnit::YearMonth
            } else {
                DurationUnit::DaySecond
            }
        });
        return TypeKind::Duration(unit);
    }
    named_type(name, &numbers).unwrap_or_else(|| {
        let text = words.first().map(name_of).unwrap_or_default();
        TypeKind::Unknown(text)
    })
}
