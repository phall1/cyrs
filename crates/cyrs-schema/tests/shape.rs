//! What an implementation gets from [`SchemaProvider`]'s defaults, and the
//! JSON form.

#![forbid(unsafe_code)]

use cyrs_schema::{EmptySchema, JsonSchema, PropertyDecl, PropertyType, SchemaProvider};

#[test]
fn the_empty_schema_knows_nothing() {
    let schema: Box<dyn SchemaProvider> = Box::new(EmptySchema);
    assert!(!schema.has_label("User") && !schema.has_relationship_type("KNOWS"));
    assert_eq!(schema.node_properties("User"), None);
    assert_eq!(schema.relationship_properties("KNOWS"), None);
    assert!(schema.relationship_endpoints("KNOWS").is_empty());
    assert!(schema.label_unique_props("User").is_empty());
    assert!(schema.rel_type_unique_props("KNOWS").is_empty());
    assert_eq!(schema.labels_compatible(&["A".into(), "B".into()]), None);
    assert_eq!(schema.function("size"), None);
    assert!(schema.procedure("db.labels").is_none());
}

#[test]
fn json_schema() {
    let schema: JsonSchema = serde_json::from_str(
        r#"{
            "labels": ["Person"],
            "rel_types": ["KNOWS"],
            "node_properties": {"Person": [{"name": "tags", "type": "List<String>", "required": true}]},
            "rel_endpoints": {"KNOWS": [{"source": "Person", "target": "Robot"}]},
            "functions": [{"name": "f", "params": ["x"], "return_type": "Int"}],
            "procedures": [{"name": "db.labels", "yield_columns": ["label"]}]
        }"#,
    )
    .unwrap();
    let tags = PropertyType::List(Box::new(PropertyType::String));
    assert_eq!(tags.to_string(), "List<String>");
    let expected = PropertyDecl::new("tags", tags, true);
    assert_eq!(schema.node_properties("Person"), Some(vec![expected]));
    assert_eq!(schema.node_properties("Robot"), None);
    assert_eq!(schema.relationship_properties("KNOWS"), Some(vec![]));
    assert_eq!(schema.relationship_endpoints("KNOWS")[0].to, "Robot");
    let function = schema.function("f").unwrap();
    assert_eq!(
        (function.params.len(), function.return_ty),
        (1, PropertyType::Int)
    );
    assert_eq!(
        schema.procedure("db.labels").unwrap().yields[0].name,
        "label"
    );
    assert!(
        serde_json::from_str::<JsonSchema>("{}")
            .unwrap()
            .labels()
            .is_empty()
    );
}
