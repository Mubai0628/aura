//! The interface settings in 设置 → 通用. A damaged file shows the defaults and an issue;
//! it never changes what a terminal is allowed to run or what the session records.
use crate::memory::current_input_matches;
use crate::{
    ConfigModule, ConfigSnapshot, ConfigValidationError, ModuleConfigDocument, SettingsFacade,
    SettingsFacadeError,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

/// The terminal a new terminal tab opens.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DefaultTerminal {
    #[default]
    PowerShell,
    Cmd,
}
impl DefaultTerminal {
    fn key(self) -> &'static str {
        match self {
            Self::PowerShell => "power_shell",
            Self::Cmd => "cmd",
        }
    }
}

/// Whether the sea behind an empty conversation moves.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundMotion {
    /// Still while Windows asks for less motion (animation effects off).
    #[default]
    System,
    On,
    Off,
}
impl BackgroundMotion {
    fn key(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::On => Some("on"),
            Self::Off => Some("off"),
        }
    }
    fn follows_system(&self) -> bool {
        *self == Self::System
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiSettings {
    /// The session's runtime readiness and tool execution record, for debugging (default off).
    pub show_debug_information: bool,
    pub default_terminal: DefaultTerminal,
    /// The plugin whose theme the window uses; none is Aura's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_theme: Option<String>,
    #[serde(default, skip_serializing_if = "BackgroundMotion::follows_system")]
    pub background_motion: BackgroundMotion,
    /// The canvases are drawn at the screen's own rate; off keeps them to 30 frames a second.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub high_frame_rate: bool,
    /// The memory page draws itself in when it opens and when another canvas opens.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub memory_entrance: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            show_debug_information: false,
            default_terminal: DefaultTerminal::default(),
            plugin_theme: None,
            background_motion: BackgroundMotion::default(),
            high_frame_rate: true,
            memory_entrance: true,
        }
    }
}

fn on() -> bool {
    true
}

fn is_on(value: &bool) -> bool {
    *value
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiSettingsSnapshot {
    pub revision: Option<u64>,
    pub settings: UiSettings,
    pub issue: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiSettingsUpdate {
    pub expected_revision: u64,
    pub settings: UiSettings,
}

pub(crate) fn settings_from_document(
    document: &ModuleConfigDocument,
) -> Result<UiSettings, ConfigValidationError> {
    // Fields this version does not use — a theme carried over by the V1 import, or a value another
    // version wrote — are kept as written and ignored; only the choices here are checked.
    let boolean = |field: &str, default| {
        document.values.get(field).map_or(Ok(default), |value| {
            value.as_bool().ok_or_else(|| ConfigValidationError::InvalidModuleFieldType {
                module: ConfigModule::Ui,
                field: field.into(),
                expected: "boolean",
            })
        })
    };
    let defaults = UiSettings::default();
    let mut settings = UiSettings {
        show_debug_information: boolean("show_debug_information", defaults.show_debug_information)?,
        high_frame_rate: boolean("high_frame_rate", defaults.high_frame_rate)?,
        memory_entrance: boolean("memory_entrance", defaults.memory_entrance)?,
        ..defaults
    };
    if let Some(value) = document.values.get("default_terminal") {
        settings.default_terminal = match value.as_str() {
            Some("power_shell") => DefaultTerminal::PowerShell,
            Some("cmd") => DefaultTerminal::Cmd,
            _ => {
                return Err(ConfigValidationError::InvalidModuleFieldType {
                    module: ConfigModule::Ui,
                    field: "default_terminal".into(),
                    expected: "\"power_shell\" or \"cmd\"",
                });
            }
        };
    }
    if let Some(value) = document.values.get("plugin_theme") {
        let name = value.as_str().filter(|name| aura_plugins::valid_plugin_name(name));
        settings.plugin_theme = Some(name.map(str::to_owned).ok_or_else(|| {
            ConfigValidationError::InvalidModuleFieldType {
                module: ConfigModule::Ui,
                field: "plugin_theme".into(),
                expected: "a plugin's name",
            }
        })?);
    }
    if let Some(value) = document.values.get("background_motion") {
        settings.background_motion = match value.as_str() {
            Some("on") => BackgroundMotion::On,
            Some("off") => BackgroundMotion::Off,
            _ => {
                return Err(ConfigValidationError::InvalidModuleFieldType {
                    module: ConfigModule::Ui,
                    field: "background_motion".into(),
                    expected: "\"on\" or \"off\"",
                });
            }
        };
    }
    Ok(settings)
}

impl SettingsFacade {
    pub fn ui_settings(&self) -> UiSettingsSnapshot {
        if self.health(ConfigModule::Ui).state == crate::DomainHealthState::Ready
            && let Ok(snapshot) = self.snapshot(ConfigModule::Ui)
            && let Ok(settings) = settings_from_document(&snapshot.document)
            && current_input_matches(self, ConfigModule::Ui, &snapshot)
        {
            return UiSettingsSnapshot {
                revision: Some(snapshot.document.revision),
                settings,
                issue: None,
            };
        }
        UiSettingsSnapshot {
            revision: None,
            settings: UiSettings::default(),
            issue: Some(
                "界面设置不可用，正在使用默认值。请重试、恢复上一版有效配置或重置此设置域。".into(),
            ),
        }
    }
    pub fn update_ui_settings(
        &self,
        expected_revision: u64,
        settings: &UiSettings,
    ) -> Result<Arc<ConfigSnapshot>, SettingsFacadeError> {
        self.update(ConfigModule::Ui, expected_revision, |values| {
            values.insert(
                "show_debug_information".into(),
                Value::Bool(settings.show_debug_information),
            );
            values.insert(
                "default_terminal".into(),
                Value::String(settings.default_terminal.key().into()),
            );
            match &settings.plugin_theme {
                Some(name) => {
                    values.insert("plugin_theme".into(), Value::String(name.clone()));
                }
                None => {
                    values.remove("plugin_theme");
                }
            }
            match settings.background_motion.key() {
                Some(key) => {
                    values.insert("background_motion".into(), Value::String(key.into()));
                }
                None => {
                    values.remove("background_motion");
                }
            }
            for (field, enabled) in [
                ("high_frame_rate", settings.high_frame_rate),
                ("memory_entrance", settings.memory_entrance),
            ] {
                if enabled {
                    values.remove(field);
                } else {
                    values.insert(field.into(), Value::Bool(false));
                }
            }
        })
    }
}
