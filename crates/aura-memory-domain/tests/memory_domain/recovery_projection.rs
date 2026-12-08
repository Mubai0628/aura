use aura_memory_domain::{GraphPayload, MemoryVaultStatus};
use serde_json::{Value, json};

#[test]
fn recovery_projection_round_trips_optional_vault_and_snapshot_fields() {
    let old = json!({"schema_version":2,"scope":"global","directory":"memory","exists":true,"valid":1,"invalid":0,
        "rebuilding":false,"watcher_error":null,"recent_changes":[]});
    let mut current = old.clone();
    current["weight_day_recovery"] =
        json!({"message":"day recovered","backup_path":"weight-day.v1.json.corrupt-example"});
    for wire in [old, current] {
        let decoded: MemoryVaultStatus =
            serde_json::from_value(wire.clone()).expect("Vault status");
        assert_eq!(serde_json::to_value(decoded).expect("encode Vault status"), wire);
    }
    let begin = json!({"kind":"begin","pending":false,"item_count":1,"selected":null});
    let mut degraded = begin.clone();
    degraded["positions_unavailable"] = json!("fixed positions unavailable");
    for wire in [begin, degraded.clone()] {
        let typed: GraphPayload = serde_json::from_value(wire.clone()).expect("begin");
        assert_eq!(serde_json::to_value(typed).expect("encode snapshot begin"), wire);
    }
    degraded["positions_unavailable"] = Value::Bool(true);
    assert!(serde_json::from_value::<GraphPayload>(degraded).is_err());
}
