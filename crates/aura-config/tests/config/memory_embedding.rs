use aura_config::{AuraPaths, ConfigModule, MemorySemanticMode, MemorySettings, SettingsFacade};
use aura_domain_common::{ContentHash, ModelProfileId};
use serde_json::json;

#[test]
fn memory_embedding_settings_are_off_in_old_documents_and_validate_selected_models() {
    let temp = tempfile::tempdir().expect("settings TEMP");
    let paths = AuraPaths::from_roots(temp.path().join("config"), temp.path().join("data"));
    let facade = SettingsFacade::open(paths.clone()).expect("settings");
    let path = paths.config_path(ConfigModule::Memory);
    std::fs::create_dir_all(path.parent().expect("config directory")).expect("set up fixture");
    std::fs::write(path, "schema_version = 1\nrevision = 2\nautomatic_maintenance = true\nevent_retention_days = 7\n")
        .expect("legacy file");
    facade.reload(ConfigModule::Memory).expect("old file remains readable");
    assert_eq!(facade.memory_settings().settings.semantic_mode, MemorySemanticMode::Off);
    assert!(facade.memory_settings().settings.semantic_online_model.is_none());
    assert!(facade.memory_settings().settings.auto_organize);

    let mut wire = json!({});
    let old: MemorySettings = serde_json::from_value(wire.clone()).expect("legacy wire");
    assert_eq!(old.semantic_mode, MemorySemanticMode::Off);
    wire["semantic_mode"] = json!("remote");
    assert!(serde_json::from_value::<MemorySettings>(wire.clone()).is_err());
    wire["semantic_mode"] = json!("online");
    let missing: MemorySettings = serde_json::from_value(wire.clone()).expect("typed route body");
    assert!(facade.update_memory_settings(2, &missing).is_err());
    let profile = ModelProfileId::new();
    wire["semantic_online_model"] = json!({
        "profile_id":profile,"dimensions":0,"binding":ContentHash::sha256(b"fixture provider")
    });
    let bad: MemorySettings = serde_json::from_value(wire.clone()).expect("typed payload");
    assert!(facade.update_memory_settings(2, &bad).is_err());
    wire["semantic_online_model"]["dimensions"] = json!(384);
    let selected: MemorySettings =
        serde_json::from_value(wire).expect("online model selection wire");
    facade.update_memory_settings(2, &selected).expect("typed selection persisted");
    let reloaded = SettingsFacade::open(paths).expect("reopen isolated data");
    assert_eq!(reloaded.memory_settings().settings, selected);
}
