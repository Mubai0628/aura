use super::*;
use aura_memory_domain::{
    MEMORY_TEST_EMBED_MAX_TEXTS, MemoryTestEmbedKind, MemoryTestEmbedRequest,
    MemoryTestEmbedResponse, MemoryTestEmbeddingIdentity,
};
use aura_memory_embedding::{EmbeddingInput, EmbeddingKind};
use std::{io::Read, path::Path};

/// Calibration reports need the response status without retaining provider bodies or headers.
#[cfg(all(feature = "memory-test-profile", not(feature = "test-hooks")))]
pub(super) fn log_http_result(status: u16, body: &[u8], model_matches: bool) {
    aura_core_base::append_core_log(
        "memory.embedding_calibration_response",
        calibration_response_fields(status, body, model_matches),
    );
}

#[cfg(any(test, all(feature = "memory-test-profile", not(feature = "test-hooks"))))]
fn calibration_response_fields(status: u16, body: &[u8], model_matches: bool) -> serde_json::Value {
    let payload = serde_json::from_slice::<serde_json::Value>(body).ok();
    let code = if status >= 400 {
        payload.as_ref().and_then(|value| {
            let code = value.pointer("/error/code")?.as_str()?;
            [
                "invalid_api_key",
                "insufficient_quota",
                "rate_limit_exceeded",
                "unsupported_country_region_territory",
                "model_not_found",
                "invalid_request_error",
                "permission_denied",
            ]
            .into_iter()
            .find(|known| *known == code)
        })
    } else {
        None
    };
    let mut summary = serde_json::json!({"http_status":status, "response_bytes":body.len(), "model_matches":model_matches, "provider_code":code});
    if let Some(rows) =
        payload.as_ref().and_then(|v| v.get("data")).and_then(serde_json::Value::as_array)
    {
        summary["rows"] = rows.len().into();
        if let Some(vector) =
            rows.first().and_then(|v| v.get("embedding")).and_then(serde_json::Value::as_array)
        {
            summary["first_dimensions"] = vector.len().into();
        }
    }
    summary
}

pub(super) fn read_calibrations(
    path: &Path,
) -> Result<BTreeMap<String, HybridProfile>, EmbeddingError> {
    const MAX_BYTES: u64 = 64 * 1024;
    let temp = std::env::temp_dir();
    let relative = path.strip_prefix(&temp).map_err(|_| EmbeddingError::Manifest)?;
    // Retain the verified files and parents while reading. A junction, symlink or hard link
    // cannot redirect the read to another file outside the test's TEMP boundary.
    let file = aura_windows_platform::open_verified_tool_output_from_root(&temp, relative)
        .map_err(|_| EmbeddingError::Manifest)?;
    let mut bytes = Vec::new();
    file.file()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| EmbeddingError::Manifest)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(EmbeddingError::Manifest);
    }
    serde_json::from_slice(&bytes).map_err(|_| EmbeddingError::Manifest)
}

impl ConfiguredOnlineEmbedding {
    pub fn association_recording_source(
        self: &Arc<Self>,
        expected: u64,
    ) -> Result<Arc<dyn EmbeddingSource>, EmbeddingError> {
        let current = self.settings.memory_settings();
        if current.revision != Some(expected) {
            return Err(EmbeddingError::SelectionChanged);
        }
        if let Some(selection @ aura_config::MemorySemanticModel::Online { .. }) =
            current.settings.semantic_model
        {
            let (target, revision, dimensions) = self.current_target(&selection)?;
            return self.target_source(selection, target, revision, dimensions);
        }
        let choice =
            current.settings.semantic_online_model.ok_or(EmbeddingError::SelectionChanged)?;
        let selected = self.selected(&choice)?;
        self.source(choice, &selected)
    }

    pub fn record_batch(
        self: &Arc<Self>,
        request: MemoryTestEmbedRequest,
    ) -> Result<MemoryTestEmbedResponse, EmbeddingError> {
        let current = self.settings.memory_settings();
        if current.revision != Some(request.expected_revision) {
            return Err(EmbeddingError::SelectionChanged);
        }
        if let Some(selection @ aura_config::MemorySemanticModel::Online { .. }) =
            &current.settings.semantic_model
        {
            let (target, _, dimensions) = self.current_target(selection)?;
            let (source, _) = self.direct_selection(selection)?;
            let identity = MemoryTestEmbeddingIdentity {
                catalog_provider_id: target.provider_key,
                catalog_model_id: target.model.clone(),
                model: target.model,
                endpoint_fingerprint: aura_domain_common::ContentHash::sha256(
                    target.url.as_bytes(),
                ),
                space_id: source.space().id().clone(),
                dimensions,
                max_input_bytes: source
                    .space()
                    .spec()
                    .max_input_bytes
                    .try_into()
                    .map_err(|_| EmbeddingError::InputLimit)?,
            };
            return record(source.as_ref(), request, identity);
        }
        let choice =
            current.settings.semantic_online_model.ok_or(EmbeddingError::SelectionChanged)?;
        let selected = self.selected(&choice)?;
        if selected.memory_revision != Revision::new(request.expected_revision) {
            return Err(EmbeddingError::SelectionChanged);
        }
        self.profile_for(&selected, choice.dimensions)?;
        let source = self.source(choice.clone(), &selected)?;
        let catalog = selected.profile.catalog.as_ref().ok_or(EmbeddingError::SelectionChanged)?;
        let max_input_bytes = source.space().spec().max_input_bytes;
        let identity = MemoryTestEmbeddingIdentity {
            catalog_provider_id: catalog.catalog_provider_id.clone(),
            catalog_model_id: catalog.catalog_model_id.clone(),
            model: selected.profile.provider_model_name.clone(),
            endpoint_fingerprint: selected.endpoint_fingerprint.clone(),
            space_id: source.space().id().clone(),
            dimensions: choice.dimensions,
            max_input_bytes: u16::try_from(max_input_bytes)
                .map_err(|_| EmbeddingError::InputLimit)?,
        };
        let result = record(source.as_ref(), request, identity);
        if self.selected(&choice)?.revisions() != selected.revisions() {
            return Err(EmbeddingError::SelectionChanged);
        }
        result
    }
}
fn record(
    source: &dyn EmbeddingSource,
    request: MemoryTestEmbedRequest,
    identity: MemoryTestEmbeddingIdentity,
) -> Result<MemoryTestEmbedResponse, EmbeddingError> {
    if !(1..=MEMORY_TEST_EMBED_MAX_TEXTS).contains(&request.texts.len()) {
        return Err(EmbeddingError::InputLimit);
    }
    let kind = match request.kind {
        MemoryTestEmbedKind::Note => EmbeddingKind::Note,
        MemoryTestEmbedKind::Query => EmbeddingKind::Query,
    };
    let inputs = request.texts.iter().map(|text| EmbeddingInput { kind, text }).collect::<Vec<_>>();
    for input in &inputs {
        if input.text.trim().is_empty() || input.text.len() > usize::from(identity.max_input_bytes)
        {
            return Err(EmbeddingError::InputLimit);
        }
        // Reject the whole batch before the first send if any item is unsafe.
        SecretScanner
            .scan_text("memory.embedding.input", &source.space().text(*input))
            .map_err(|_| EmbeddingError::Credentials)?;
    }
    let batch = source.encode(&inputs);
    #[cfg(all(feature = "memory-test-profile", not(feature = "test-hooks")))]
    if let Err(error) = &batch {
        aura_core_base::append_core_log(
            "memory.embedding_calibration_issue",
            serde_json::json!({"code":error.code()}),
        );
    }
    let vectors = batch?.inputs.into_iter().map(|input| input.vector).collect();
    Ok(MemoryTestEmbedResponse { identity, vectors })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn calibration_http_diagnostics_keep_only_the_status_and_known_error_codes() {
        for (code, expected) in
            [("insufficient_quota", Some("insufficient_quota")), ("private fixture detail", None)]
        {
            let body = serde_json::to_vec(
                &serde_json::json!({"error":{"code":code, "message":"private fixture message"}}),
            )
            .expect("serialize the provider error fixture");
            assert_eq!(
                calibration_response_fields(429, &body, false),
                serde_json::json!({"http_status":429,"response_bytes":body.len(),"model_matches":false,"provider_code":expected})
            );
        }
    }

    #[test]
    fn only_a_bounded_temp_file_can_replace_the_release_table() {
        let root = tempfile::tempdir().expect("TEMP");
        let owner = root.path().join("owner");
        fs::create_dir(&owner).expect("fixture directory");
        let file = owner.join("calibration.json");
        fs::write(&file, r#"{"fixture/fixture-embed/2":{"minimum_cosine":0.72,"rrf_k":40,"aggregation":"maximum"}}"#)
            .expect("fixture calibration");
        let table = read_calibrations(&file).expect("valid contained table");
        assert_eq!(table["fixture/fixture-embed/2"].rrf_k, 40);
        let link = root.path().join("redirect");
        let external = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../resources/models")
            .canonicalize()
            .expect("external directory with a valid table");
        junction::create(&external, &link).expect("fixture junction");
        let redirected = read_calibrations(&link.join("memory-embedding-online-profiles.v1.json"));
        junction::delete(link).expect("remove fixture junction");
        assert_eq!(redirected, Err(EmbeddingError::Manifest));
        let alias = root.path().join("linked.json");
        fs::hard_link(&file, &alias).expect("fixture hard link");
        assert_eq!(read_calibrations(&alias), Err(EmbeddingError::Manifest));
        fs::remove_file(alias).expect("remove fixture alias");
        for bad in [
            owner,
            root.path().join("missing.json"),
            std::env::temp_dir(),
            Path::new("relative.json").to_path_buf(),
        ] {
            assert_eq!(read_calibrations(&bad), Err(EmbeddingError::Manifest));
        }
        fs::write(&file, b"not JSON").expect("invalid table");
        assert_eq!(read_calibrations(&file), Err(EmbeddingError::Manifest));
        fs::write(&file, vec![b' '; 64 * 1024 + 1]).expect("oversize table");
        assert_eq!(read_calibrations(&file), Err(EmbeddingError::Manifest));
    }
}
