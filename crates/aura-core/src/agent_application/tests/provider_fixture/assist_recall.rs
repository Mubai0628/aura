use super::{Value, flat_call, json};

pub(super) fn reply(body: &Value, ordinal: usize) -> Value {
    let (name, args) = match ordinal {
        0 | 2 | 3 => (
            "memory.search",
            json!({"scope":"project","queries":[{"fields":["body"],"query":"题名规范","limit":3}]}),
        ),
        1 => (
            "memory.read",
            json!({"target":{"kind":"path","scope":"project","path":"rules/report-b.md"}}),
        ),
        _ => return json!({"role":"assistant","content":"Finished reading the project rule."}),
    };
    let release = aura_tool_registry::agent_release::release().expect("release");
    let _ = release.entry(name).expect("memory tool");
    let wire = aura_model_domain::provider_clean_wire_tool_name(name);
    assert!(
        body["tools"]
            .as_array()
            .expect("exposed tools")
            .iter()
            .any(|t| t["function"]["name"] == wire)
    );
    json!({"role":"assistant","tool_calls":[{
        "index":0,"id":format!("call_memory_{ordinal}"),"type":"function",
        "function":{"name":wire,"arguments":flat_call("Read the requested project rule",args)}
    }]})
}
