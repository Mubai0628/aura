use std::sync::Mutex;

use aura_context_domain::{
    ContextBudgetSnapshot, ContextProjectionSnapshot, ContextUsageSummaryView,
};
use aura_domain_common::{
    ArtifactId, ContentHash, ContextProjectionSnapshotId, EndpointId, EventId,
    ModelExecutionSnapshotId, ModelProfileId, ModelStepId, PromptBundleSnapshotId, ProviderId,
    Revision, SessionId, SessionSequence, ToolBatchId, ToolCallId, ToolRegistrySnapshotId,
    TurnTaskId, UtcTimestamp,
};
use aura_model_domain::{
    EndpointAuthScheme, LogicalConversationItem, ModelApiFormat, ModelAttachmentSnapshot,
    ModelExecutionSnapshot, ModelOutputFormat, ModelOutputRequest, ResolvedModelRequestOptions,
};
use aura_persistence_v2::V2Store;
use aura_security_contract::ModelEgressPolicyVersion;
use aura_tool_contract::{
    ModelVisibleToolResultOutcomeV1, ModelVisibleToolSuccessPayloadV1, ToolRegistrySnapshotRef,
    ToolSchemaSetSnapshotV1,
};
use serde_json::json;

use super::*;

/// Builds a valid uncompressed 1x1 RGB PNG with distinct pixel bytes `(r, g, b)`.
fn tiny_png(r: u8, g: u8, b: u8) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffff_u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }
    fn adler32(bytes: &[u8]) -> u32 {
        let mut a = 1_u32;
        let mut b = 0_u32;
        for &byte in bytes {
            a = (a + u32::from(byte)) % 65_521;
            b = (b + a) % 65_521;
        }
        (b << 16) | a
    }
    fn chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(&kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    // IHDR: 1x1, 8-bit truecolor (color type 2)
    chunk(&mut out, *b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
    // Raw scanline: filter=0 + RGB
    let raw = [0_u8, r, g, b];
    // Stored zlib stream: CMF=0x78, FLG=0x01, BFINAL=1/BTYPE=00, LEN=4, NLEN=!4, raw, Adler32
    let mut zlib = vec![0x78, 0x01, 0x01, 0x04, 0x00, 0xfb, 0xff];
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    chunk(&mut out, *b"IDAT", &zlib);
    chunk(&mut out, *b"IEND", &[]);
    out
}

fn open_test_store() -> (tempfile::TempDir, Mutex<V2Store>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = V2Store::create(&dir.path().join("v2")).expect("create v2 store");
    (dir, Mutex::new(store))
}

fn seed_step_with_pool(
    store: &Mutex<V2Store>,
    session_id: SessionId,
    agent_run_id: AgentRunId,
    step_id: ModelStepId,
    step_ordinal: i64,
    prior_pictures: &[AgentFilePictureResult],
    attachments: &[ModelAttachmentSnapshot],
) {
    let now = UtcTimestamp::now();
    let context_id = ContextProjectionSnapshotId::new();
    let snapshot_id = ModelExecutionSnapshotId::new();
    let items: Vec<LogicalConversationItem> = prior_pictures
        .iter()
        .map(|pic| {
            let outcome = ModelVisibleToolResultOutcomeV1::Succeeded {
                payload: ModelVisibleToolSuccessPayloadV1::StructuredJson {
                    value: serde_json::to_value(pic).expect("serialize pic"),
                },
            };
            let content = json!({ "outcome": outcome }).to_string();
            let event_id = pic
                .image_artifact_id
                .and_then(|aid| {
                    attachments
                        .iter()
                        .find(|att| att.artifact_id == aid)
                        .map(|att| att.source_event_id)
                })
                .unwrap_or_else(EventId::new);
            LogicalConversationItem::ToolResult {
                source_event_id: event_id,
                tool_call_id: ToolCallId::new(),
                tool_name: "fs.read".to_owned(),
                content_hash: ContentHash::sha256(content.as_bytes()),
                content,
                is_error: false,
            }
        })
        .collect();

    let registry_ref = ToolRegistrySnapshotRef {
        tool_registry_snapshot_id: ToolRegistrySnapshotId::new(),
        registry_revision: Revision::INITIAL,
        content_hash: aura_domain_common::jcs::CanonicalHashV1::sha256(b"reg"),
    };
    let tool_schema_set =
        ToolSchemaSetSnapshotV1::new(registry_ref.clone(), vec![]).expect("empty schema set");
    let model_profile_id = ModelProfileId::new();
    let context_snapshot = ContextProjectionSnapshot {
        snapshot_version: 1,
        id: context_id,
        session_id,
        turn_task_id: TurnTaskId::new(),
        agent_run_id,
        model_step_id: step_id,
        prompt_bundle_snapshot_id: PromptBundleSnapshotId::new(),
        active_prompt_module_ids: vec![],
        model_profile_id,
        budget: ContextBudgetSnapshot {
            policy: "test".to_owned(),
            runtime_effective_window_tokens: 128_000,
            estimated_input_tokens: 100,
            effective_max_output_tokens: 4_096,
            output_reserve_tokens: 4_096,
            safety_reserve_tokens: 1_024,
            request_input_budget_tokens: 122_880,
            item_estimates: vec![],
        },
        sections: vec![],
        tool_schema_set,
        effective_tool_bindings: vec![],
        conversation_items: items,
        task_state_replay: None,
        attachments: attachments.to_vec(),
        active_task_lineage_id: None,
        instruction_envelope_artifact_id: ArtifactId::new(),
        instruction_envelope_hash: ContentHash::sha256(b"env"),
        model_egress_policy_version: ModelEgressPolicyVersion::V1,
        model_egress_manifest_artifact_id: ArtifactId::new(),
        model_egress_manifest_hash: ContentHash::sha256(b"egress"),
        output_request: ModelOutputRequest {
            format: ModelOutputFormat::Text,
            effective_max_output_tokens: 4_096,
        },
        history_cutoff: SessionSequence::new(1),
        context_usage: ContextUsageSummaryView {
            runtime_effective_window_tokens: 128_000,
            used_input_tokens: 0,
            estimated: true,
            segments: vec![],
        },
        snapshot_hash: ContentHash::sha256(b"snap"),
        created_at: now,
    };
    let mut request_options = ResolvedModelRequestOptions::output_only(4_096);
    request_options.image_input = true;
    let exec_snapshot = ModelExecutionSnapshot {
        id: snapshot_id,
        model_step_id: step_id,
        provider_id: ProviderId::new(),
        endpoint_id: EndpointId::new(),
        model_profile_id,
        provider_display_name: "Test".to_owned(),
        endpoint_display_name: "Test".to_owned(),
        model_name: "test-vision".to_owned(),
        readable_ref: "test/test/test-vision".to_owned(),
        api_format: ModelApiFormat::OpenAiResponses,
        auth_scheme: EndpointAuthScheme::None,
        base_url: "http://127.0.0.1:1".to_owned(),
        resolved_request_url: "http://127.0.0.1:1/v1/responses".to_owned(),
        openai_organization_id: None,
        openai_project_id: None,
        anthropic_workspace_id: None,
        chat_output_token_field: None,
        chat_instruction_role: None,
        endpoint_config_revision: 1,
        model_config_revision: 1,
        runtime_effective_window_tokens: 128_000,
        historical_snapshot_max_tokens: 64_000,
        compaction_threshold_percent: None,
        request_options,
        historical_tool_call_wire_bindings: vec![],
        credential_id: None,
        credential_revision: None,
        credential_binding_fingerprint: None,
        context_snapshot_id: context_id,
        prompt_bundle_snapshot_id: context_snapshot.prompt_bundle_snapshot_id,
        endpoint_fingerprint: ContentHash::sha256(b"fp"),
        upload_limit_bytes_per_minute:
            aura_model_domain::default_provider_upload_limit_bytes_per_minute(),
        created_at: now,
    };

    let ctx_json = serde_json::to_string(&context_snapshot).expect("encode ctx");
    let exec_json = serde_json::to_string(&exec_snapshot).expect("encode exec");
    let mut guard = store.lock().expect("store lock");
    let workspace_id = format!("wsp_test_{}", session_id);
    let turn_id = context_snapshot.turn_task_id.to_string();
    let now_str = now.to_string();
    guard
        .database
        .unit_of_work(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO workspaces VALUES(?1,'test',?2,'online',1,'{}')",
                [workspace_id.clone(), format!("C:\\test\\{workspace_id}")],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO sessions VALUES(?1,?2,'test','active',?3,?3)",
                [session_id.to_string(), workspace_id, now_str],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO turn_tasks VALUES(?1,?2,'running',1,'{}')",
                [turn_id.clone(), session_id.to_string()],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO agent_runs VALUES(?1,?2,NULL,'running',1,'{}')",
                [agent_run_id.to_string(), turn_id],
            )?;
            tx.execute(
                "INSERT INTO context_snapshots VALUES(?1,?2,?3,?4)",
                [
                    context_id.to_string(),
                    session_id.to_string(),
                    registry_ref.tool_registry_snapshot_id.to_string(),
                    ctx_json,
                ],
            )?;
            tx.execute(
                "INSERT INTO model_execution_snapshots VALUES(?1,?2,?3,?4,?5)",
                [
                    snapshot_id.to_string(),
                    session_id.to_string(),
                    exec_snapshot.endpoint_id.to_string(),
                    exec_snapshot.model_profile_id.to_string(),
                    exec_json,
                ],
            )?;
            tx.execute(
                "INSERT INTO model_steps VALUES(?1,?2,?3,?4,'running','{}')",
                [
                    step_id.to_string(),
                    agent_run_id.to_string(),
                    step_ordinal.to_string(),
                    snapshot_id.to_string(),
                ],
            )?;
            Ok::<(), aura_persistence_core::PersistenceCoreError>(())
        })
        .expect("seed step");
}

#[allow(clippy::too_many_arguments)]
fn run_admit(
    store: &Mutex<V2Store>,
    coordinator: &BatchImageCoordinator,
    batch_id: ToolBatchId,
    ordinal: u32,
    session_id: SessionId,
    agent_run_id: AgentRunId,
    step_id: ModelStepId,
    path: &str,
    png: Vec<u8>,
    replace_images: Vec<String>,
) -> AgentFilePictureResult {
    let in_flight = coordinator.begin_in_flight(batch_id, ordinal).expect("in flight");
    let picture = Picture {
        path: path.to_owned(),
        media_type: "image/png",
        size: png.len() as u64,
        bytes: Some(png),
        replace_images,
    };
    let meta = PictureCallMeta {
        batch_id,
        call_ordinal: ordinal,
        owner: format!("op_test_{ordinal}"),
        session_id,
        agent_run_id,
        model_step_id: step_id,
    };
    let value = admit_picture(coordinator, meta, picture, in_flight, || {
        Ok(store.lock().expect("store lock"))
    })
    .expect("admit picture");
    serde_json::from_value(value).expect("parse AgentFilePictureResult")
}

#[test]
fn pictures_are_told_by_their_first_bytes() {
    assert_eq!(picture_type(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"), Some("image/png"));
    assert_eq!(picture_type(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
    assert_eq!(picture_type(b"GIF89a\x01\0"), Some("image/gif"));
    assert_eq!(picture_type(b"RIFF\x24\0\0\0WEBPVP8 "), Some("image/webp"));
    for other in [&b"PK\x03\x04"[..], b"%PDF-1.7", b"plain text", b"RIFF\0\0\0\0WAVE"] {
        assert_eq!(picture_type(other), None);
    }
}

#[test]
fn sixteen_slot_lifecycle_dedup_full_refusal_and_batch_evictions_via_sqlite() {
    let (_dir, store) = open_test_store();
    let coordinator = BatchImageCoordinator::default();
    let session_id = SessionId::new();
    let agent_run_id = AgentRunId::new();
    let step1 = ModelStepId::new();
    seed_step_with_pool(&store, session_id, agent_run_id, step1, 1, &[], &[]);

    let batch1 = ToolBatchId::new();
    let mut results = Vec::new();
    let mut attachments = Vec::new();
    for i in 0..16_u8 {
        let png = tiny_png(i * 10, i * 5, 200 - i);
        let res = run_admit(
            &store,
            &coordinator,
            batch1,
            u32::from(i) + 1,
            session_id,
            agent_run_id,
            step1,
            &format!("frames/f{i}.png"),
            png.clone(),
            vec![],
        );
        assert!(res.shown_to_model, "slot {} should be shown", i + 1);
        assert_eq!(res.image_slot_id.as_deref(), Some(format!("img_{}", i + 1).as_str()));
        let aid = res.image_artifact_id.expect("artifact persisted");
        let stored = aura_persistence_core::artifact::read(
            store.lock().expect("lock").database.connection(),
            aid,
            &session_id.to_string(),
        )
        .expect("artifact readable by session");
        assert_eq!(stored, png);
        attachments.push(ModelAttachmentSnapshot {
            source_event_id: EventId::new(),
            artifact_id: aid,
            file_reference_id: None,
            display_name: res.path.clone(),
            media_type: res.media_type.clone(),
            byte_length: stored.len() as u64,
            content_hash: ContentHash::sha256(&stored),
        });
        results.push(res);
    }

    // 17th distinct image in full pool is refused with full inventory.
    let overflow = run_admit(
        &store,
        &coordinator,
        batch1,
        17,
        session_id,
        agent_run_id,
        step1,
        "frames/overflow.png",
        tiny_png(250, 250, 250),
        vec![],
    );
    assert!(!overflow.shown_to_model);
    assert!(overflow.image_artifact_id.is_none());
    let pool = overflow.image_pool.expect("pool status");
    assert_eq!((pool.used, pool.remaining, pool.limit), (16, 0, 16));

    // Step 2: reload active pool from persisted context snapshot; duplicate content reuses img_3.
    let step2 = ModelStepId::new();
    seed_step_with_pool(&store, session_id, agent_run_id, step2, 2, &results, &attachments);
    let batch2 = ToolBatchId::new();
    let dup = run_admit(
        &store,
        &coordinator,
        batch2,
        1,
        session_id,
        agent_run_id,
        step2,
        "frames/copy_of_f2.png",
        tiny_png(20, 10, 198),
        vec![],
    );
    assert!(!dup.shown_to_model);
    assert!(dup.image_artifact_id.is_none());
    assert_eq!(dup.image_slot_id.as_deref(), Some("img_3"));
    assert_eq!(dup.image_pool.as_ref().map(|p| p.used), Some(16));

    // Failed/text call with replace_images dropping its in-flight guard causes zero phantom eviction.
    let failed_guard = coordinator.begin_in_flight(batch2, 2).expect("guard");
    drop(failed_guard);
    let still_full = run_admit(
        &store,
        &coordinator,
        batch2,
        3,
        session_id,
        agent_run_id,
        step2,
        "frames/still_full.png",
        tiny_png(240, 10, 10),
        vec![],
    );
    assert!(!still_full.shown_to_model);
    assert_eq!(still_full.image_pool.as_ref().map(|p| p.used), Some(16));

    // Batch-evict img_1..img_10 while reading new1, then read new2 & new3 -> 9/16.
    let evict_ids: Vec<String> = (1..=10).map(|n| format!("img_{n}")).collect();
    let new1 = run_admit(
        &store,
        &coordinator,
        batch2,
        4,
        session_id,
        agent_run_id,
        step2,
        "frames/new1.png",
        tiny_png(11, 22, 33),
        evict_ids,
    );
    assert!(new1.shown_to_model);
    assert_eq!(new1.replaced_artifact_ids.len(), 10);
    assert_eq!(new1.image_slot_id.as_deref(), Some("img_17"));
    assert_eq!(new1.image_pool.as_ref().map(|p| (p.used, p.remaining)), Some((7, 9)));

    let new2 = run_admit(
        &store,
        &coordinator,
        batch2,
        5,
        session_id,
        agent_run_id,
        step2,
        "frames/new2.png",
        tiny_png(44, 55, 66),
        vec![],
    );
    assert!(new2.shown_to_model);
    assert_eq!(new2.image_slot_id.as_deref(), Some("img_18"));
    assert_eq!(new2.image_pool.as_ref().map(|p| p.used), Some(8));

    // Batch-evict ["all"] clears all 8 active slots and loads fresh image into 1/16.
    let cleared = run_admit(
        &store,
        &coordinator,
        batch2,
        6,
        session_id,
        agent_run_id,
        step2,
        "frames/fresh.png",
        tiny_png(77, 88, 99),
        vec!["all".to_owned()],
    );
    assert!(cleared.shown_to_model);
    assert_eq!(cleared.replaced_artifact_ids.len(), 8);
    assert_eq!(cleared.image_slot_id.as_deref(), Some("img_19"));
    assert_eq!(cleared.image_pool.as_ref().map(|p| (p.used, p.remaining)), Some((1, 15)));
}

#[test]
fn parallel_in_flight_picture_calls_commit_slots_in_call_order() {
    let coordinator = BatchImageCoordinator::default();
    let batch_id = ToolBatchId::new();
    let order = Mutex::new(Vec::<u32>::new());

    let g1 = coordinator.begin_in_flight(batch_id, 1).expect("g1");
    let g2 = coordinator.begin_in_flight(batch_id, 2).expect("g2");

    std::thread::scope(|s| {
        s.spawn(|| {
            let mut pools = coordinator.lock_in_call_order(batch_id, 2).expect("lock 2");
            order.lock().expect("order").push(2);
            g2.complete(&mut pools);
        });

        std::thread::sleep(Duration::from_millis(40));
        {
            let mut pools = coordinator.lock_in_call_order(batch_id, 1).expect("lock 1");
            order.lock().expect("order").push(1);
            g1.complete(&mut pools);
        }
    });

    assert_eq!(*order.lock().expect("order"), vec![1, 2]);
}
