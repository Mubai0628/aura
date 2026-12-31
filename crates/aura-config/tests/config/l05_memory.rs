use aura_config::{AuraPaths, ConfigModule, SettingsFacade};
use serde_json::json;

#[test]
fn invalid_memory_at_startup_is_preserved_instead_of_restoring_an_enabled_lkg() {
    let temp = tempfile::tempdir().expect("TEMP");
    let paths = AuraPaths::from_roots(temp.path().join("config"), temp.path().join("data"));
    let facade = SettingsFacade::open(paths.clone()).expect("settings");
    facade.update_memory_settings(1, &aura_config::MemorySettings::default()).expect("enabled LKG");
    drop(facade);
    let bad = b"schema_version = 1\nrevision = 3\nassist_recall = 'bad'\n";
    std::fs::write(paths.config_path(ConfigModule::Memory), bad).expect("bad input");
    let reopened = SettingsFacade::open(paths.clone()).expect("other domains stay available");
    assert!(!reopened.memory_settings().settings.assist_recall);
    assert!(reopened.memory_settings().issue.is_some());
    assert_eq!(std::fs::read(paths.config_path(ConfigModule::Memory)).expect("preserved"), bad);
    assert!(reopened.snapshot(ConfigModule::Tools).is_ok());
}

#[test]
fn defaults_are_enabled_but_invalid_external_config_disables_without_overwriting_and_can_be_recovered()
 {
    use aura_config::{MemorySettings, recovery::ConfigRecoveryAction};
    let temp = tempfile::tempdir().expect("TEMP");
    let paths = AuraPaths::from_roots(temp.path().join("config"), temp.path().join("data"));
    let facade = SettingsFacade::open(paths.clone()).expect("settings");
    assert_eq!(facade.memory_settings().settings, MemorySettings::default());
    facade
        .update_memory_settings(
            1,
            &MemorySettings { global_auto_recall: false, ..Default::default() },
        )
        .expect("save");
    let damaged = b"schema_version = 1\nrevision = 3\nglobal_auto_recall = 'not a bool'\n";
    std::fs::write(paths.config_path(ConfigModule::Memory), damaged)
        .expect("external invalid edit");
    assert!(facade.reload(ConfigModule::Memory).is_err());
    assert!(!facade.memory_settings().settings.global_auto_recall);
    assert!(facade.memory_settings().issue.is_some());
    assert_eq!(
        std::fs::read(paths.config_path(ConfigModule::Memory)).expect("raw preserved"),
        damaged
    );
    let preview = facade.plan_domain_recovery(ConfigModule::Memory).expect("preview");
    assert!(preview.allows(ConfigRecoveryAction::RestorePreviousValid));
    facade
        .apply_domain_recovery(&preview, ConfigRecoveryAction::RestorePreviousValid)
        .expect("explicit restore");
    assert!(!facade.memory_settings().settings.global_auto_recall, "restores valid user choice");
    assert!(facade.snapshot(ConfigModule::Memory).expect("valid").document.revision > 2);
}

#[test]
fn memory_configuration_rejects_bad_values_and_does_not_publish_them() {
    let temp = tempfile::tempdir().expect("TEMP");
    let paths = AuraPaths::from_roots(temp.path().join("config"), temp.path().join("data"));
    let facade = SettingsFacade::open(paths).expect("settings");
    for (field, value) in [
        ("assist_recall", json!("yes")),
        ("global_auto_recall", json!("yes")),
        ("native_association", json!({"search_related_total":129})),
        ("global_root", json!("C:/forbidden")),
    ] {
        assert!(
            facade
                .update(ConfigModule::Memory, 1, |values| {
                    values.insert(field.into(), value);
                })
                .is_err(),
            "{field} must be rejected before publication"
        );
        assert_eq!(facade.snapshot(ConfigModule::Memory).expect("unchanged").document.revision, 1);
    }
}

#[test]
fn assist_recall_defaults_on_in_old_documents_persists_and_fails_closed() {
    let temp = tempfile::tempdir().expect("TEMP");
    let paths = AuraPaths::from_roots(temp.path().join("config"), temp.path().join("data"));
    let facade = SettingsFacade::open(paths.clone()).expect("settings");
    let path = paths.config_path(ConfigModule::Memory);
    std::fs::create_dir_all(path.parent().expect("config directory")).expect("settings directory");
    std::fs::write(
        &path,
        "schema_version = 1\nrevision = 2\nautomatic_maintenance = true\nevent_retention_days = 7\n",
    )
    .expect("legacy settings");
    facade.reload(ConfigModule::Memory).expect("legacy document accepted");
    let snapshot = || serde_json::to_value(facade.memory_settings()).expect("settings JSON");
    assert!(snapshot()["issue"].is_null());
    assert_eq!(snapshot()["settings"]["assist_recall"], true);
    assert_eq!(snapshot()["settings"]["global_auto_recall"], true);
    assert_eq!(snapshot()["settings"]["auto_organize"], true);

    let legacy_wire = json!({});
    let parsed_legacy = serde_json::from_value::<aura_config::MemorySettings>(legacy_wire.clone())
        .expect("legacy wire settings");
    assert!(parsed_legacy.global_auto_recall);
    assert!(parsed_legacy.auto_organize);
    let mut invalid_wire = legacy_wire;
    invalid_wire["global_auto_recall"] = json!("false");
    assert!(serde_json::from_value::<aura_config::MemorySettings>(invalid_wire).is_err());

    let settings = serde_json::from_value(json!({
        "assist_recall":false,"global_auto_recall":false,"auto_organize":false
    }))
    .expect("typed update");
    let revision = facade.memory_settings().revision.expect("revision");
    facade.update_memory_settings(revision, &settings).expect("save");
    let reopened = SettingsFacade::open(paths).expect("reopen");
    let saved = serde_json::to_value(reopened.memory_settings()).expect("saved settings");
    assert_eq!(saved["settings"]["assist_recall"], false);
    assert_eq!(saved["settings"]["global_auto_recall"], false);
    assert_eq!(saved["settings"]["auto_organize"], false);
    assert!(saved["settings"].get("automatic_maintenance").is_none());
    assert!(saved["settings"].get("event_retention_days").is_none());

    std::fs::write(path, "schema_version = 1\nrevision = 4\nassist_recall = 1\n")
        .expect("bad input");
    assert!(reopened.reload(ConfigModule::Memory).is_err());
    let degraded = serde_json::to_value(reopened.memory_settings()).expect("degraded settings");
    assert_eq!(degraded["settings"]["assist_recall"], false);
    assert_eq!(degraded["settings"]["global_auto_recall"], false);
    assert_eq!(degraded["settings"]["auto_organize"], false);
    let issue = degraded["issue"].as_str().expect("reason for unavailable settings");
    assert!(issue.contains("辅助召回") && issue.contains("关闭"));
}

#[test]
fn native_memory_settings_share_one_revision_and_recover_their_declared_defaults() {
    use aura_config::{MemorySettings, recovery::ConfigRecoveryAction};
    let root = tempfile::tempdir().expect("isolated config");
    let paths = AuraPaths::from_roots(root.path().join("cfg"), root.path().join("data"));
    let facade = SettingsFacade::open(paths.clone()).expect("settings");
    let configured: MemorySettings = serde_json::from_value(json!({
        "assist_recall": false,
        "global_auto_recall": false,
        "native_association": {
            "ordinary_rare_words": false, "auto_tags": true, "associated_recall": true,
            "search_related": false, "search_related_per_result": 1, "search_related_total": 3,
            "weighted_recall": true, "similar_memory_policy": "annotate_write",
            "cross_vault_link_owner": "global"
        }
    }))
    .expect("declared switches");
    let initial = facade.memory_settings().revision.expect("initial revision");
    facade.update_memory_settings(initial, &configured).expect("save switches");
    drop(facade);
    let facade = SettingsFacade::open(paths).expect("reopen settings");
    assert_eq!(facade.memory_settings().settings, configured);
    assert!(facade.update_memory_settings(initial, &MemorySettings::default()).is_err());
    assert_eq!(facade.memory_settings().settings, configured);
    let preview = facade.plan_domain_recovery(ConfigModule::Memory).expect("preview reset");
    assert!(preview.allows(ConfigRecoveryAction::ResetToDefault));
    facade.apply_domain_recovery(&preview, ConfigRecoveryAction::ResetToDefault).expect("reset");
    assert_eq!(facade.memory_settings().settings, MemorySettings::default());
}
