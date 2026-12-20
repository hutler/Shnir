#![forbid(unsafe_code)]
use serde_json::{Value as V, json};
use shnir_protocol::OPS;
use std::future::Future;
pub async fn handle<F, Fut>(r: V, initialized: &mut bool, call: F) -> Option<V>
where
    F: FnOnce(String, V) -> Fut,
    Fut: Future<Output = anyhow::Result<V>>,
{
    let id = r.get("id")?;
    let err =
        |code, msg: &str| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}});
    let method = r["method"].as_str().unwrap_or_default();
    if !*initialized && method != "initialize" {
        return Some(err(-32600, "Initialize first"));
    }
    let val = match method {
        "initialize" => {
            *initialized = true;
            json!({"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"shnir","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => {
            let Ok(caps) = call("capabilities".into(), json!({})).await else {
                return Some(err(-32001, "Access denied"));
            };
            if !caps["operations"].is_array() {
                return Some(err(-32001, "Access denied"));
            }
            let tools:Vec<V>=OPS.iter().filter(|o|caps["operations"].as_array().is_some_and(|a|a.contains(&o["name"]))).map(|o|json!({"name":o["name"],"description":o["description"],"inputSchema":o["input_schema"],"outputSchema":o["output_schema"],"annotations":{"readOnlyHint":o["effect"]=="read"}})).collect();
            json!({"tools":tools})
        }
        "tools/call" => {
            let name = r["params"]["name"].as_str().unwrap_or_default();
            if !OPS.iter().any(|o| o["name"] == name) {
                return Some(err(-32602, "Unknown tool"));
            }
            let args = r["params"].get("arguments").cloned().unwrap_or(json!({}));
            let v = call(name.to_string(), args)
                .await
                .unwrap_or_else(|_| json!({"error":{"code":"unavailable"}}));
            json!({"isError":v.get("error").is_some(),"structuredContent":v,"content":[{"type":"text","text":v.to_string()}]})
        }
        _ => return Some(err(-32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":val}))
}
