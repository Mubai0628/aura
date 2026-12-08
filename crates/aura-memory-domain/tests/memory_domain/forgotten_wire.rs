use aura_domain_common::{ArtifactId, MemoryId};
use aura_memory_domain::{
    GraphTagsRequest, MemoryDesktopSnapshot, MemoryForgetRequest, MemoryForgottenListRequest,
};
use serde_json::json;

#[test]
fn forgotten_wire_binds_target_hash_and_accepts_only_the_desktop_revision() {
    let id = MemoryId::new();
    let vault = json!({"scope":"global"});
    let valid = json!({"vault":vault,"id":id,"expected_hash":"a".repeat(64)});
    let request =
        serde_json::from_value::<MemoryForgetRequest>(valid.clone()).expect("valid request");
    assert_eq!(request.id, id);
    for value in ["abc".into(), "A".repeat(64), "1".repeat(65)] {
        let mut bad = valid.clone();
        bad["expected_hash"] = json!(value);
        assert!(serde_json::from_value::<MemoryForgetRequest>(bad).is_err());
    }
    let mut extra = valid;
    extra["status"] = json!("active");
    assert!(serde_json::from_value::<MemoryForgetRequest>(extra).is_err());
    assert!(serde_json::from_value::<MemoryForgottenListRequest>(json!({"vault":vault})).is_ok());
    assert!(
        serde_json::from_value::<MemoryDesktopSnapshot>(json!({"vaults":[],"schema_version":2}))
            .is_ok()
    );
    for obsolete in [
        json!({"vaults":[],"schema_version":1}),
        json!({"vaults":[],"schema_version":2,"recent_runs":[]}),
    ] {
        assert!(serde_json::from_value::<MemoryDesktopSnapshot>(obsolete).is_err());
    }
    let tags = json!({"session":{"subscription_id":ArtifactId::new(),"scope_epoch":"1"},"graph_revision":"2"});
    assert!(serde_json::from_value::<GraphTagsRequest>(tags.clone()).is_ok());
    let mut extra = tags;
    extra["width"] = json!(90);
    assert!(serde_json::from_value::<GraphTagsRequest>(extra).is_err());
}
