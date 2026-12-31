//! Memory settings for recall and native association.
mod native;
use crate::{
    ConfigModule, ConfigSnapshot, ConfigValidationError, ModuleConfigDocument, SettingsFacade,
    SettingsFacadeError,
};
use aura_domain_common::{ContentHash, EndpointId, ModelProfileId};
pub use native::{CrossVaultLinkOwner, NativeAssociationSettings, SimilarMemoryPolicy};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemorySemanticMode {
    #[default]
    Off,
    Local,
    Online,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryOnlineEmbedding {
    pub profile_id: ModelProfileId,
    pub binding: ContentHash,
    #[schemars(range(min = 1, max = 4096))]
    pub dimensions: u16,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MemorySemanticModel {
    #[default]
    Off,
    Local,
    Online {
        endpoint_id: EndpointId,
        #[schemars(length(min = 1, max = 256))]
        model: String,
        #[schemars(range(min = 1, max = 4096))]
        dimensions: u16,
    },
}

impl MemorySemanticModel {
    pub const fn mode(&self) -> MemorySemanticMode {
        match self {
            Self::Off => MemorySemanticMode::Off,
            Self::Local => MemorySemanticMode::Local,
            Self::Online { .. } => MemorySemanticMode::Online,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySettings {
    #[serde(default = "enabled_by_default")]
    pub assist_recall: bool,
    #[serde(default = "enabled_by_default")]
    pub global_auto_recall: bool,
    #[serde(default = "enabled_by_default")]
    pub auto_organize: bool,
    #[serde(default)]
    pub semantic_mode: MemorySemanticMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_online_model: Option<MemoryOnlineEmbedding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_model: Option<MemorySemanticModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_endpoint_binding: Option<ContentHash>,
    #[serde(default)]
    pub native_association: NativeAssociationSettings,
}
impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            assist_recall: enabled_by_default(),
            global_auto_recall: enabled_by_default(),
            auto_organize: enabled_by_default(),
            semantic_mode: MemorySemanticMode::Off,
            semantic_online_model: None,
            semantic_model: None,
            semantic_endpoint_binding: None,
            native_association: NativeAssociationSettings::default(),
        }
    }
}

const fn enabled_by_default() -> bool {
    true
}
impl MemorySettings {
    pub fn validate(&self) -> Result<(), ConfigValidationError> {
        self.native_association.validate()?;
        if let Some(MemorySemanticModel::Online { model, dimensions, .. }) = &self.semantic_model
            && (model.trim() != model
                || model.is_empty()
                || model.len() > 256
                || model.chars().any(char::is_control)
                || !(1..=4096).contains(dimensions))
        {
            return Err(ConfigValidationError::Semantic(
                "invalid vector model name or dimensions".into(),
            ));
        }
        if self.semantic_model.is_none()
            && self.semantic_mode == MemorySemanticMode::Online
            && self.semantic_online_model.is_none()
        {
            return Err(ConfigValidationError::Semantic(
                "选择在线语义关联前，请先选定一个嵌入模型。".into(),
            ));
        }
        if self
            .semantic_online_model
            .as_ref()
            .is_some_and(|model| !(1..=4096).contains(&model.dimensions))
        {
            return Err(ConfigValidationError::Semantic(
                "embedding dimensions must be 1..4096".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySettingsSnapshot {
    pub revision: Option<u64>,
    pub settings: MemorySettings,
    pub issue: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySettingsUpdate {
    pub expected_revision: u64,
    pub settings: MemorySettings,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorModelSettings {
    pub revision: Option<u64>,
    pub semantic_model: MemorySemanticModel,
    pub issue: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorModelSettingsUpdate {
    pub expected_revision: u64,
    pub semantic_model: MemorySemanticModel,
}

pub(crate) fn settings_from_document(
    document: &ModuleConfigDocument,
) -> Result<MemorySettings, ConfigValidationError> {
    for field in document.values.keys() {
        if !matches!(
            field.as_str(),
            "assist_recall"
                | "global_auto_recall"
                | "auto_organize"
                | "native_association"
                | "automatic_maintenance"
                | "event_retention_days"
                | "semantic_mode"
                | "semantic_online_model"
                | "semantic_model"
                | "semantic_endpoint_binding"
        ) {
            return Err(ConfigValidationError::UnknownModuleField {
                module: ConfigModule::Memory,
                field: field.clone(),
            });
        }
    }
    let mut settings = MemorySettings::default();
    for (field, setting) in [
        ("assist_recall", &mut settings.assist_recall),
        ("global_auto_recall", &mut settings.global_auto_recall),
        ("auto_organize", &mut settings.auto_organize),
    ] {
        if let Some(value) = document.values.get(field) {
            *setting =
                value.as_bool().ok_or_else(|| ConfigValidationError::InvalidModuleFieldType {
                    module: ConfigModule::Memory,
                    field: field.into(),
                    expected: "boolean",
                })?;
        }
    }
    if !document.values.contains_key("auto_organize")
        && let Some(value) = document.values.get("automatic_maintenance")
    {
        settings.auto_organize =
            value.as_bool().ok_or_else(|| ConfigValidationError::InvalidModuleFieldType {
                module: ConfigModule::Memory,
                field: "automatic_maintenance".into(),
                expected: "boolean",
            })?;
    }
    if let Some(value) = document.values.get("native_association") {
        settings.native_association =
            deserialize_setting("native_association", value, "native association policy")?;
    }
    if let Some(value) = document.values.get("semantic_model") {
        let model: MemorySemanticModel =
            deserialize_setting("semantic_model", value, "vector model selection")?;
        settings.semantic_mode = model.mode();
        settings.semantic_model = Some(model);
    }
    if settings.semantic_model.is_none()
        && let Some(value) = document.values.get("semantic_mode")
    {
        settings.semantic_mode =
            deserialize_setting("semantic_mode", value, "off, local, or online")?;
    }
    if settings.semantic_model.is_none()
        && let Some(value) = document.values.get("semantic_online_model")
    {
        settings.semantic_online_model =
            Some(deserialize_setting("semantic_online_model", value, "embedding model selection")?);
    }
    if let Some(value) = document.values.get("semantic_endpoint_binding") {
        settings.semantic_endpoint_binding =
            Some(deserialize_setting("semantic_endpoint_binding", value, "endpoint fingerprint")?);
    }
    settings.validate()?;
    Ok(settings)
}
fn deserialize_setting<T: serde::de::DeserializeOwned>(
    field: &str,
    value: &Value,
    expected: &'static str,
) -> Result<T, ConfigValidationError> {
    serde_json::from_value(value.clone()).map_err(|_| {
        ConfigValidationError::InvalidModuleFieldType {
            module: ConfigModule::Memory,
            field: field.into(),
            expected,
        }
    })
}

impl SettingsFacade {
    pub fn memory_settings(&self) -> MemorySettingsSnapshot {
        if self.health(ConfigModule::Memory).state == crate::DomainHealthState::Ready
            && let Ok(snapshot) = self.snapshot(ConfigModule::Memory)
            && let Ok(settings) = settings_from_document(&snapshot.document)
            && current_input_matches(self, ConfigModule::Memory, &snapshot)
        {
            return MemorySettingsSnapshot {
                revision: Some(snapshot.document.revision),
                settings,
                issue: None,
            };
        }
        MemorySettingsSnapshot {
            revision: None,
            settings: MemorySettings {
                assist_recall: false,
                global_auto_recall: false,
                auto_organize: false,
                ..Default::default()
            },
            issue: Some(
                "记忆设置不可用。辅助召回与自动整理已关闭。请重试、恢复上一版有效配置或重置此设置域。记忆文件不会被重置。".into(),
            ),
        }
    }
    pub fn update_memory_settings(
        &self,
        expected_revision: u64,
        settings: &MemorySettings,
    ) -> Result<Arc<ConfigSnapshot>, SettingsFacadeError> {
        settings.validate().map_err(|source| SettingsFacadeError::Validation {
            module: ConfigModule::Memory,
            source,
        })?;
        self.update(ConfigModule::Memory, expected_revision, |values| {
            values.insert("assist_recall".into(), Value::Bool(settings.assist_recall));
            values.insert("global_auto_recall".into(), Value::Bool(settings.global_auto_recall));
            values.insert("auto_organize".into(), Value::Bool(settings.auto_organize));
            values.remove("automatic_maintenance");
            values.remove("event_retention_days");
            values.insert(
                "native_association".into(),
                serde_json::json!(settings.native_association),
            );
            values.remove("semantic_endpoint_binding");
            if let Some(binding) = &settings.semantic_endpoint_binding {
                values.insert("semantic_endpoint_binding".into(), serde_json::json!(binding));
            }
            if let Some(selection) = &settings.semantic_model {
                values.insert("semantic_model".into(), serde_json::json!(selection));
                values.remove("semantic_mode");
                values.remove("semantic_online_model");
            } else {
                values.remove("semantic_model");
                values.insert("semantic_mode".into(), serde_json::json!(settings.semantic_mode));
                if let Some(selection) = &settings.semantic_online_model {
                    values.insert("semantic_online_model".into(), serde_json::json!(selection));
                } else {
                    values.remove("semantic_online_model");
                }
            }
        })
    }
}

/// Whether the served snapshot is the file on disk now, not a last-known-good fallback.
pub(crate) fn current_input_matches(
    facade: &SettingsFacade,
    module: ConfigModule,
    snapshot: &ConfigSnapshot,
) -> bool {
    match crate::service::read_config_file(module, &facade.paths().config_path(module)) {
        Ok(bytes) => crate::parse_document(module, &bytes)
            .is_ok_and(|document| document == *snapshot.document),
        Err(SettingsFacadeError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            snapshot.source == crate::ConfigSource::Default
        }
        _ => false,
    }
}
