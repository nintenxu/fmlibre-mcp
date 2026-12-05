//! An MCP (Model Context Protocol) server over stdio that lets an AI agent read and edit a running Football Manager 27,
//! built on FMLibreEditor's own core: the same build profiles, the same checks before every write, the same undo.
//! An unofficial community project: not part of FMLibreEditor, and not supported by its maintainer.
//!
//! The game is opened read-only unless the user starts the server with --allow-writes or FMLIBRE_MCP_ALLOW_WRITES=1
//! (which the Claude Desktop extension's Allow edits setting sets).
//!
//! The protocol is JSON-RPC 2.0, one message per line on stdin and stdout. Nothing but protocol messages is written
//! to stdout; diagnostics go to stderr.

#[cfg(any(windows, target_os = "macos"))]
mod names;
#[cfg(any(windows, target_os = "macos"))]
mod server;

use std::io::{BufRead, Write};

use serde_json::{Value, json};

/// The protocol revision this server speaks when the client does not name one.
const PROTOCOL_VERSION: &str = "2025-06-18";

const INSTRUCTIONS: &str = "Live access to a running Football Manager 27 single-player save, through FMLibreEditor's \
core. Start with fm_connect (FM27 must be running with a save loaded). Find people with fm_search_players / \
fm_search_staff / fm_search_clubs, read them with fm_get_* and fm_read_values, and change them with fm_set_values. \
Values are as the game shows them (attributes 1-20, dates YYYY-MM-DD, money in pounds) unless raw is true. Use \
dryRun on fm_set_values to preview a change, and tell the user what you are about to change before a large edit. \
Every write is logged; fm_undo takes one back. Changes show in the game once the user presses Continue. Nation names are in the game's display language (fm_list_nations lists them). If the game \
loads another save, call fm_reload before editing again. Writes are off unless the user turned on Allow edits \
(Claude Desktop extension) or started the server with --allow-writes; fm_status says which. Do not edit while the FMLibreEditor app is also editing the same game.";

fn main() {
    let mut server = new_server();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> = batch.into_iter().filter_map(|m| handle(&mut server, m)).collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            Ok(message) => handle(&mut server, message),
            Err(err) => Some(error_reply(Value::Null, -32700, &format!("Parse error: {err}"))),
        };
        if let Some(reply) = reply {
            let _ = writeln!(stdout, "{reply}");
            let _ = stdout.flush();
        }
    }
}

/// The reply to one message, or none for a notification or a reply from the client.
fn handle(server: &mut Server, message: Value) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).map(str::to_owned);
    let (Some(id), Some(method)) = (id, method) else {
        return None;
    };
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    Some(match method.as_str() {
        "initialize" => {
            let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL_VERSION);
            ok_reply(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "fmlibre-mcp", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => ok_reply(id, json!({})),
        "tools/list" => ok_reply(id, json!({ "tools": tool_list() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let (text, is_error) = match call_tool(server, &name, args) {
                // Compact: indentation would only cost the agent tokens.
                Ok(value) => (serde_json::to_string(&value).unwrap_or_default(), false),
                Err(message) => (message, true),
            };
            ok_reply(id, json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }))
        }
        // The server offers tools only; some clients ask for the rest anyway, and get empty lists, not errors.
        "resources/list" => ok_reply(id, json!({ "resources": [] })),
        "resources/templates/list" => ok_reply(id, json!({ "resourceTemplates": [] })),
        "prompts/list" => ok_reply(id, json!({ "prompts": [] })),
        _ => error_reply(id, -32601, &format!("Method not found: {method}")),
    })
}

/// Whether a switch's text turns it on. Only a clear yes does: Claude Desktop extensions pass an unticked checkbox as
/// "false", which must leave writes off.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn switched_on(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

fn ok_reply(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error_reply(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

#[cfg(any(windows, target_os = "macos"))]
type Server = server::Server;

#[cfg(any(windows, target_os = "macos"))]
fn new_server() -> Server {
    // Read-only unless the user turns writes on, with --allow-writes or FMLIBRE_MCP_ALLOW_WRITES=1.
    let by_flag = std::env::args().skip(1).any(|a| a == "--allow-writes");
    let by_env = std::env::var("FMLIBRE_MCP_ALLOW_WRITES").is_ok_and(|v| switched_on(&v));
    server::Server::new(!(by_flag || by_env))
}

#[cfg(any(windows, target_os = "macos"))]
fn tool_list() -> Value {
    server::tool_list()
}

#[cfg(any(windows, target_os = "macos"))]
fn call_tool(server: &mut Server, name: &str, args: Value) -> Result<Value, String> {
    server.call(name, args)
}

// Football Manager 27 runs on Windows and macOS only: elsewhere the server answers, but every tool says so.
#[cfg(not(any(windows, target_os = "macos")))]
struct Server;

#[cfg(not(any(windows, target_os = "macos")))]
fn new_server() -> Server {
    Server
}

#[cfg(not(any(windows, target_os = "macos")))]
fn tool_list() -> Value {
    json!([])
}

#[cfg(not(any(windows, target_os = "macos")))]
fn call_tool(_: &mut Server, _: &str, _: Value) -> Result<Value, String> {
    Err("fmlibre-mcp only works on Windows and macOS, where Football Manager 27 runs.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::switched_on;

    #[test]
    fn only_a_clear_yes_turns_writes_on() {
        for on in ["1", "true", "TRUE", " yes ", "on"] {
            assert!(switched_on(on), "{on:?} should turn writes on");
        }
        for off in ["", "0", "false", "False", "no", "off", "${user_config.allow_writes}", "2"] {
            assert!(!switched_on(off), "{off:?} should leave writes off");
        }
    }
}
