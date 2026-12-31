//! A provider's default connection, backups, and upload limit settings.
pub(super) fn register(generator: &mut schemars::SchemaGenerator) {
    generator.subschema_for::<aura_model_domain::ModelProviderConnectionsRequest>();
    generator.subschema_for::<aura_model_domain::ModelProviderUploadLimitRequest>();
}
