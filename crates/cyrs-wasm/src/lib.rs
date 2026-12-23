//! The WebAssembly binding (spec 0004 §4): the operations of `cyrs-agent` as
//! methods of a JavaScript class.
//!
//! ```js
//! const db = new CypherDatabase();
//! const { diagnostics } = db.check("RETURN x");
//! ```
//!
//! Every method returns the response as an object, whose `op` is `"error"` if
//! something was wrong with the request. `dialect` is `"gql_aligned"`, the
//! default, or `"open_cypher_v9"`. Offsets count bytes of UTF-8, not the
//! UTF-16 units of a JavaScript string.

#![forbid(unsafe_code)]

use cyrs_agent::Session;
use js_sys::JSON;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

/// A session of the front end.
#[wasm_bindgen]
#[derive(Debug, Default)]
pub struct CypherDatabase(Session);

#[wasm_bindgen]
#[allow(clippy::needless_pass_by_value)] // What `wasm_bindgen` can pass.
impl CypherDatabase {
    /// A session without a schema.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The version of the responses.
    #[wasm_bindgen(js_name = protoVersion)]
    #[must_use]
    pub fn proto_version() -> u32 {
        cyrs_agent::PROTO_VERSION
    }

    /// Answers any request, given as an object.
    pub fn request(&mut self, request: JsValue) -> JsValue {
        let request = JSON::stringify(&request)
            .ok()
            .and_then(|json| json.as_string());
        let response = self.0.respond(&request.unwrap_or_default());
        JSON::parse(&response).unwrap_or(JsValue::NULL)
    }

    /// The syntax tree and errors.
    pub fn parse(&mut self, text: &str, dialect: Option<String>) -> JsValue {
        self.ask(json!({"op": "parse", "text": text}), dialect)
    }

    /// Everything wrong with a query, and with `lints` what is bad style.
    pub fn check(&mut self, text: &str, dialect: Option<String>, lints: Option<bool>) -> JsValue {
        let lints = lints.unwrap_or(false);
        self.ask(
            json!({"op": "check", "text": text, "lints": lints}),
            dialect,
        )
    }

    /// What could be typed at `offset`.
    pub fn complete(&mut self, text: &str, offset: u32, dialect: Option<String>) -> JsValue {
        self.ask(
            json!({"op": "complete", "text": text, "offset": offset}),
            dialect,
        )
    }

    /// What is at `offset`.
    pub fn hover(&mut self, text: &str, offset: u32, dialect: Option<String>) -> JsValue {
        self.ask(
            json!({"op": "hover", "text": text, "offset": offset}),
            dialect,
        )
    }

    /// The formatted text, or the same text if it does not parse.
    #[must_use]
    pub fn format(&mut self, text: &str) -> String {
        let response = self
            .0
            .respond(&json!({"op": "format", "text": text}).to_string());
        let response: Value = serde_json::from_str(&response).unwrap_or_default();
        response["formatted"].as_str().unwrap_or(text).to_owned()
    }

    /// Applies the fixes with these ids.
    pub fn rewrite(
        &mut self,
        text: &str,
        fix_ids: Vec<String>,
        dialect: Option<String>,
    ) -> JsValue {
        self.ask(
            json!({"op": "rewrite", "text": text, "fix_ids": fix_ids}),
            dialect,
        )
    }

    /// The plan.
    pub fn plan(&mut self, text: &str, dialect: Option<String>) -> JsValue {
        self.ask(json!({"op": "plan", "text": text}), dialect)
    }

    /// The plan in words.
    pub fn explain(&mut self, text: &str, dialect: Option<String>) -> JsValue {
        self.ask(json!({"op": "explain", "text": text}), dialect)
    }

    /// Checks later queries against a schema, given as an object.
    #[wasm_bindgen(js_name = schemaSet)]
    pub fn schema_set(&mut self, schema: JsValue) -> JsValue {
        let schema = JSON::stringify(&schema)
            .ok()
            .and_then(|json| json.as_string());
        let schema: Value = serde_json::from_str(&schema.unwrap_or_default()).unwrap_or_default();
        self.ask(json!({"op": "schema_set", "schema_json": schema}), None)
    }

    /// Forgets the schema.
    #[wasm_bindgen(js_name = schemaClear)]
    pub fn schema_clear(&mut self) -> JsValue {
        self.ask(json!({"op": "schema_clear"}), None)
    }

    fn ask(&mut self, mut request: Value, dialect: Option<String>) -> JsValue {
        if let Some(dialect) = dialect {
            request["dialect"] = dialect.into();
        }
        JSON::parse(&self.0.respond(&request.to_string())).unwrap_or(JsValue::NULL)
    }
}
