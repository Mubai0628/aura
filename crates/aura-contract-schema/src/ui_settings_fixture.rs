use anyhow::Result;
use aura_config::{UiSettings, UiSettingsSnapshot, UiSettingsUpdate};
use serde_json::json;

pub(crate) const PATH: &str = "fixtures/contracts/ui-settings.v1.json";

pub(crate) fn bytes() -> Result<Vec<u8>> {
    let defaults =
        UiSettingsSnapshot { revision: Some(1), settings: UiSettings::default(), issue: None };
    let update = UiSettingsUpdate {
        expected_revision: 1,
        settings: UiSettings {
            high_frame_rate: false,
            memory_entrance: false,
            ..UiSettings::default()
        },
    };
    let updated =
        UiSettingsSnapshot { revision: Some(2), settings: update.settings.clone(), issue: None };
    crate::pretty_json(&json!({ "get": defaults, "update": update, "updated": updated }))
}
