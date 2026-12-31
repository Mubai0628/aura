use super::*;
use crate::agent_application::memory_maintenance::{
    facts::{build_recall_query, extract_code_tokens},
    tools::{
        CreateMemoryArgs, EditMemoryArgs, EditMode, RecordEventArgs, ReplaceSnippet, schema_set,
    },
};
use aura_domain_common::{Revision, ToolRegistrySnapshotId};
use aura_memory::MemoryStatus;
use aura_tool_contract::ToolRegistrySnapshotRef;

fn sample_snapshot(title: &str, body: &str, tags: &[&str]) -> MaintenanceNoteSnapshot {
    MaintenanceNoteSnapshot {
        id: MemoryId::new(),
        path: "experience/sample.md".into(),
        hash: "a".repeat(64),
        status: MemoryStatus::Active,
        title: title.into(),
        category: "experience".into(),
        tags: tags.iter().map(|t| (*t).into()).collect(),
        importance: 3,
        body: body.into(),
    }
}

#[test]
fn partial_edit_preserves_untouched_text_and_tags_and_stacks_multiple_edits() {
    let mut refs = RefRegistry::default();
    let snap = sample_snapshot(
        "IndexTTS 处理经验",
        "# IndexTTS 处理经验\n\n- 现象：长句末尾吞复数。\n- 修复：双空格分词。\n",
        &["index-tts", "asr"],
    );
    let ref_id = refs.register_snapshot(MemoryScope::Global, snap.clone());
    let known = refs.get(&ref_id).expect("registered").clone();
    let mut staging = DraftStaging::default();

    staging
        .apply_edit(
            &known,
            &snap,
            EditMemoryArgs {
                ref_id: ref_id.clone(),
                title: None,
                append_bullets: vec!["同音词也适用双空格分词。".into()],
                replace_text: vec![ReplaceSnippet {
                    old: "长句末尾吞复数。".into(),
                    new: "长句末尾吞复数 /z/。".into(),
                }],
                body: None,
                add_tags: vec!["shadowing".into(), "asr".into()],
                remove_tags: vec!["obsolete".into()],
                tags: None,
                category: None,
                importance: None,
                mode: None,
                summary: None,
                aura_purpose: Some("补充同音词场景".into()),
            },
        )
        .expect("first edit");

    // Second stacked edit removes one tag and changes importance without wiping first edit.
    staging
        .apply_edit(
            &known,
            &snap,
            EditMemoryArgs {
                ref_id: ref_id.clone(),
                title: None,
                append_bullets: vec![],
                replace_text: vec![],
                body: None,
                add_tags: vec![],
                remove_tags: vec!["index-tts".into()],
                tags: None,
                category: None,
                importance: Some(5),
                mode: None,
                summary: None,
                aura_purpose: None,
            },
        )
        .expect("stacked edit");

    let output = staging.into_output();
    assert_eq!(output.candidates.len(), 1);
    let MemoryCandidate::Update { target, expected_hash, content, .. } = &output.candidates[0]
    else {
        panic!("expected update candidate");
    };
    assert_eq!(*target, snap.id);
    assert_eq!(expected_hash, &snap.hash);
    assert!(content.body.contains("长句末尾吞复数 /z/。"));
    assert!(content.body.contains("- 修复：双空格分词。"));
    assert!(content.body.contains("- 同音词也适用双空格分词。"));
    assert_eq!(content.tags, vec!["asr", "shadowing"]);
    assert_eq!(content.importance, Some(5));
    assert_eq!(content.basis, "补充同音词场景");
}

#[test]
fn replace_text_errors_on_missing_or_ambiguous_match() {
    let mut refs = RefRegistry::default();
    let snap = sample_snapshot("重复", "# 重复\n- 同样的内容\n- 同样的内容\n", &[]);
    let ref_id = refs.register_snapshot(MemoryScope::Project, snap.clone());
    let known = refs.get(&ref_id).expect("registered").clone();
    let mut staging = DraftStaging::default();

    let missing = staging
        .apply_edit(
            &known,
            &snap,
            EditMemoryArgs {
                ref_id: ref_id.clone(),
                title: None,
                append_bullets: vec![],
                replace_text: vec![ReplaceSnippet { old: "不存在".into(), new: "新".into() }],
                body: None,
                add_tags: vec![],
                remove_tags: vec![],
                tags: None,
                category: None,
                importance: None,
                mode: None,
                summary: None,
                aura_purpose: None,
            },
        )
        .expect_err("missing replace target should fail");
    assert!(missing.contains("did not match"));

    let ambiguous = staging
        .apply_edit(
            &known,
            &snap,
            EditMemoryArgs {
                ref_id: ref_id.clone(),
                title: None,
                append_bullets: vec![],
                replace_text: vec![ReplaceSnippet {
                    old: "同样的内容".into(),
                    new: "修改后".into(),
                }],
                body: None,
                add_tags: vec![],
                remove_tags: vec![],
                tags: None,
                category: None,
                importance: None,
                mode: None,
                summary: None,
                aura_purpose: None,
            },
        )
        .expect_err("ambiguous replace target should fail");
    assert!(ambiguous.contains("matched 2 places"));
}

#[test]
fn create_memory_auto_derives_path_basis_and_rejects_secrets() {
    let mut staging = DraftStaging::default();
    staging
        .apply_create(CreateMemoryArgs {
            title: "ASR 等价白名单".into(),
            category: "experience".into(),
            body: "- 数字和同音词可加本地等价。\n- 单复数丢尾必须失败。".into(),
            scope: None,
            tags: vec!["asr".into(), "asr".into()],
            importance: None,
            summary: None,
            aura_purpose: None,
        })
        .expect("create without summary");

    let secret_err = staging
        .apply_create(CreateMemoryArgs {
            title: "泄露测试".into(),
            category: "project".into(),
            body: "OPENAI_API_KEY=sk-1234567890abcdef1234567890abcdef".into(),
            scope: None,
            tags: vec![],
            importance: None,
            summary: None,
            aura_purpose: None,
        })
        .expect_err("secret should be rejected");
    assert!(secret_err.contains("secret"));

    staging
        .apply_event(RecordEventArgs {
            title: "EP20 交付".into(),
            summary: "EP20 通过全流程终验。".into(),
        })
        .expect("event");

    let output = staging.into_output();
    assert_eq!(output.candidates.len(), 1);
    assert_eq!(output.events.len(), 1);
    let MemoryCandidate::Create { scope, path, content } = &output.candidates[0] else {
        panic!("expected create");
    };
    assert_eq!(*scope, MemoryScope::Project);
    assert_eq!(path.as_str(), "experience/asr-等价白名单.md");
    assert!(content.body.starts_with("# ASR 等价白名单\n\n- "));
    assert_eq!(content.basis, "数字和同音词可加本地等价。");
    assert_eq!(content.tags, vec!["asr"]);
}

#[test]
fn supersede_mode_and_mutation_bounds_are_enforced() {
    let mut refs = RefRegistry::default();
    let snap = sample_snapshot("旧决定", "# 旧决定\n- 默认 60% 压缩\n", &[]);
    let ref_id = refs.register_snapshot(MemoryScope::Project, snap.clone());
    let known = refs.get(&ref_id).expect("registered").clone();
    let mut staging = DraftStaging::default();
    staging
        .apply_edit(
            &known,
            &snap,
            EditMemoryArgs {
                ref_id,
                title: None,
                append_bullets: vec![],
                replace_text: vec![ReplaceSnippet { old: "60%".into(), new: "85%".into() }],
                body: None,
                add_tags: vec![],
                remove_tags: vec![],
                tags: None,
                category: None,
                importance: None,
                mode: Some(EditMode::Supersede),
                summary: Some("用户改为 85%".into()),
                aura_purpose: None,
            },
        )
        .expect("supersede");

    for i in 0..4 {
        staging
            .apply_create(CreateMemoryArgs {
                title: format!("Topic {i}"),
                category: "project".into(),
                body: format!("- detail {i}"),
                scope: None,
                tags: vec![],
                importance: None,
                summary: None,
                aura_purpose: None,
            })
            .expect("within limit");
    }
    assert!(
        staging
            .apply_create(CreateMemoryArgs {
                title: "Too many".into(),
                category: "project".into(),
                body: "- overflow".into(),
                scope: None,
                tags: vec![],
                importance: None,
                summary: None,
                aura_purpose: None,
            })
            .is_err()
    );
    let output = staging.into_output();
    assert!(matches!(output.candidates[0], MemoryCandidate::Supersede { .. }));
}

#[test]
fn recall_query_and_code_tokens_cover_short_request_with_rich_answer() {
    let query = build_recall_query(
        "现在不玩游戏了",
        "EP20 已完成交付，修改了 `episodes/ep20/orthography.py` 和 `video_renderer/src/ep20.test.ts`。",
    );
    assert!(query.contains("现在不玩游戏了"));
    assert!(query.contains("EP20 已完成交付"));

    let tokens = extract_code_tokens(
        "修复 `orthography.py` 与 `ep20_just_one_thing_trap_L2.mp4`，普通词忽略。",
        &["运行命令 episodes/ep20/pipeline_cli.py".into()],
    );
    assert!(tokens.contains("orthography.py"));
    assert!(tokens.contains("ep20_just_one_thing_trap_L2.mp4"));
    assert!(tokens.contains("episodes/ep20/pipeline_cli.py"));
}

#[test]
fn deterministic_tool_schema_set_is_valid_and_stable() {
    let registry = ToolRegistrySnapshotRef {
        tool_registry_snapshot_id: ToolRegistrySnapshotId::from_bytes([1; 16]),
        registry_revision: Revision::INITIAL,
        content_hash: aura_domain_common::jcs::CanonicalHashV1::sha256(b"registry"),
    };
    let a = schema_set(registry.clone()).expect("first schema set");
    let b = schema_set(registry).expect("second schema set");
    assert_eq!(a.tools.len(), 5);
    assert_eq!(a.tool_set_hash, b.tool_set_hash);
    assert!(a.tools.windows(2).all(|pair| pair[0].tool_id < pair[1].tool_id));
}

#[test]
fn pure_chinese_title_produces_readable_path() {
    let mut staging = DraftStaging::default();
    staging
        .apply_create(CreateMemoryArgs {
            title: "记忆整理架构".into(),
            category: "architecture".into(),
            body: "- 模型负责内容决策，Aura 负责结构校验。".into(),
            scope: None,
            tags: vec![],
            importance: None,
            summary: None,
            aura_purpose: None,
        })
        .expect("create chinese note");
    let output = staging.into_output();
    let MemoryCandidate::Create { path, .. } = &output.candidates[0] else {
        panic!("expected create");
    };
    assert_eq!(path.as_str(), "architecture/记忆整理架构.md");
}

#[test]
fn redact_secrets_in_text_preserves_surrounding_rules() {
    let raw = "超时 60 秒并退避重试；KEY=sk-proj-TestSecretToken1234567890abcdef1234567890 不要入库。\n第二行：ghp_1234567890abcdef1234567890abcdef123456 同样脱敏。";
    let redacted = super::super::loop_runner::redact_secrets_in_text(raw);
    assert!(aura_secret_scanner::detect_text(&redacted).is_none(), "redacted={redacted}");
    assert!(redacted.contains("超时 60 秒"));
    assert!(redacted.contains("[REDACTED_SECRET]"));
    assert!(!redacted.contains("TestSecretToken"));
    assert_eq!(
        super::super::loop_runner::redact_secrets_in_text("普通文本无密钥"),
        "普通文本无密钥"
    );
}

#[test]
fn recall_query_and_code_tokens_capture_interventions_and_failures() {
    let enriched = [
        "严禁使用 Markdown 表格，统一改用列表。",
        "shell.run node scripts/build_check.mjs 退出码 1 ERR_WIN_PATH 改传 --windows-safe",
        "校验通过",
    ]
    .join("\n");
    let query = build_recall_query("运行构建脚本", &enriched);
    assert!(query.contains("严禁使用 Markdown 表格"));
    assert!(query.contains("ERR_WIN_PATH"));
    let tokens = extract_code_tokens(
        "校验通过",
        &["node scripts/build_check.mjs --windows-safe 退出码 1".into()],
    );
    assert!(tokens.contains("scripts/build_check.mjs"), "tokens={tokens}");
}
