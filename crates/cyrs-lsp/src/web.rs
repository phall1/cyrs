//! The server in a browser: a dedicated worker that speaks the protocol in
//! posted messages, each a string or an object (spec 0004 §7).

#![allow(missing_docs)] // For what `wasm_bindgen` generates.

use lsp_server::{Message, Request, Response};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{DedicatedWorkerGlobalScope, MessageEvent, console};

use crate::Server;

/// Starts the server in the worker that calls it.
///
/// # Errors
/// If the caller is not a dedicated worker.
#[wasm_bindgen]
pub fn start_lsp() -> Result<(), JsValue> {
    let worker: DedicatedWorkerGlobalScope = js_sys::global()
        .dyn_into()
        .map_err(|_| JsValue::from_str("start_lsp: not in a dedicated worker"))?;
    let mut server = None;
    let scope = worker.clone();
    let receive = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let result = parse(&event.data()).and_then(|message| {
            for reply in respond(&mut server, message)? {
                let json = serde_json::to_string(&reply).map_err(|e| e.to_string())?;
                let posted = scope.post_message(&JsValue::from_str(&json));
                posted.map_err(|e| format!("{e:?}"))?;
            }
            Ok(())
        });
        if let Err(error) = result {
            console::warn_1(&JsValue::from_str(&format!("cyrs-lsp: {error}")));
        }
    });
    worker.set_onmessage(Some(receive.as_ref().unchecked_ref()));
    receive.forget();
    Ok(())
}

fn parse(data: &JsValue) -> Result<Message, String> {
    let json = data
        .as_string()
        .or_else(|| js_sys::JSON::stringify(data).ok()?.as_string());
    let json = json.ok_or("a message that is not JSON")?;
    serde_json::from_str(&json).map_err(|e| e.to_string())
}

fn respond(server: &mut Option<Server>, message: Message) -> Result<Vec<Message>, String> {
    match (server, message) {
        (Some(server), message) => Ok(server.handle(message)),
        (server, Message::Request(Request { id, method, params })) if method == "initialize" => {
            let params = serde_json::from_value(params).map_err(|e| e.to_string())?;
            *server = Some(Server::new(params));
            let result = serde_json::json!({ "capabilities": crate::server_capabilities() });
            Ok(vec![Response::new_ok(id, result).into()])
        }
        _ => Err("a message before `initialize`".to_owned()),
    }
}
