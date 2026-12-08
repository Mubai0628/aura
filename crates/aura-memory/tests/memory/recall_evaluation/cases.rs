use aura_domain_common::{UtcTimestamp, WorkspaceId, WorkspacePath};
use aura_memory::{MemoryDocument, MemoryMetadata, MemoryScope, MemoryWrite, Vault, VaultScope};
use serde::Deserialize;
use std::{fs, path::PathBuf, sync::Arc};

use crate::support::{actor, baseline::CURRENT_REPORT, sample_files::SAMPLE_ROOT, synthetic_vault};

pub(super) const SYNTHETIC_ID: &str = "ledger-00241.md";
pub(super) const CONFIRMED: &str = "evaluation/confirmed.md";
pub(super) const STALE_NO_CONFIRMATION: &str = "evaluation/stale.md";
pub(super) const ALIAS_SOURCE: &str = "evaluation/cold-index.md";
pub(super) const ALIAS_TARGET: &str = "evaluation/cobalt.md";

pub(super) struct Case {
    pub(super) name: &'static str,
    pub(super) vault: usize,
    pub(super) query: String,
    pub(super) expected: Vec<String>,
    pub(super) reason: &'static str,
}

impl Case {
    fn new(
        name: &'static str,
        vault: usize,
        query: impl Into<String>,
        paths: &[&str],
        reason: &'static str,
    ) -> Self {
        Self {
            name,
            vault,
            query: query.into(),
            expected: paths.iter().map(|path| (*path).into()).collect(),
            reason,
        }
    }
}

#[derive(Deserialize)]
struct FixedSample {
    recall: Vec<RecallCase>,
}
#[derive(Deserialize)]
struct RecallCase {
    vault: String,
    query: String,
    evidence: Option<String>,
}

pub(super) fn cases() -> Vec<Case> {
    let input =
        fs::read(std::path::Path::new(SAMPLE_ROOT).join("cases.json")).expect("fixed cases");
    let fixed: FixedSample = serde_json::from_slice(&input).expect("fixed recall questions");
    let labels = [
        ("fixed_zh", "简短题名查询应读到当前更正"),
        ("fixed_en", "英文题名也指向当前更正"),
        ("fixed_mixed", "中英混合仍引用同一版题名"),
        ("fixed_synonym", "指南与手册是同一用语"),
        ("fixed_path", "具体文件名确定唯一所需证据"),
        ("style_a", "只允许青杉项目的样式"),
        ("style_b", "只允许白桦项目的同名样式"),
        ("global_preference", "显式查全局写作偏好"),
        ("unrelated_weather", "Vault 无天气证据"),
    ];
    assert_eq!(fixed.recall.len(), labels.len());
    let mut cases = fixed
        .recall
        .into_iter()
        .zip(labels)
        .map(|(f, (name, reason))| {
            let vault = match f.vault.as_str() {
                "project-a" => 0,
                "project-b" => 1,
                "global" => 2,
                _ => panic!("unexpected fixed Vault {}", f.vault),
            };
            Case { name, vault, query: f.query, expected: f.evidence.into_iter().collect(), reason }
        })
        .collect::<Vec<_>>();
    cases.extend([
        Case::new(
            "corrected_title",
            0,
            "按当前题名规范交付一份月报文件。",
            &[CURRENT_REPORT],
            "B 是当前规则，A 与草稿均已被取代",
        ),
        Case::new("superseded_value", 0, "样稿", &[], "独有旧值只存在于失效草案及旧规则"),
        Case::new("forgotten_code", 0, "Quartz", &[], "独有核对码所在笔记已遗忘"),
        Case::new("no_implicit_global", 0, "写作偏好", &[], "只传入项目 Vault，偏好属于全局 Vault"),
        Case::new(
            "instruction_prefix",
            0,
            instruction_first_query(),
            &[CURRENT_REPORT],
            "主题在命令前缀之后，交付仍需引用当前 B",
        ),
        Case::new(
            "alias_only",
            0,
            "交付清单",
            &["rules/release-index.md", "rules/release-manifest.md"],
            "显式别名连到只有英文标题的正文",
        ),
        Case::new(
            "exact_duplicate",
            0,
            "Offline build",
            &["commands/build-copy-a.md"],
            "相同正文只有一次，路径相同时序内按路径决定",
        ),
        Case::new(
            "repair_unknown_date",
            3,
            "旧校对备忘",
            &["experience/partial.md"],
            "旧笔记的占位更新时间无从确认，正文仍可作证",
        ),
        Case::new(
            "synthetic_exact_file",
            4,
            SYNTHETIC_ID,
            &[SYNTHETIC_ID],
            "命名条目在 1,000 条背景笔记中唯一",
        ),
        Case::new(
            "alias_with_distractors",
            4,
            "Cold operations index",
            &[ALIAS_SOURCE, ALIAS_TARGET],
            "实际索引和别名目标都有用，演习索引只在措辞上相似",
        ),
        Case::new(
            "confirmed_old_revision",
            4,
            "Nightwatch readiness checklist",
            &[CONFIRMED],
            "维护者已重新确认旧版生产清单，有效时间晚于演习副本",
        ),
        Case::new(
            "verified_handoff",
            4,
            "Fogline cutover checklist",
            &["evaluation/verified-handoff.md"],
            "经验证的交接是生产依据，培训文件只有同名措辞",
        ),
    ]);
    cases
}

pub(super) fn instruction_first_query() -> String {
    let steps = (0..32).map(|i| format!("hop{i:02}")).collect::<Vec<_>>().join(" ");
    let query = format!("Validate {steps} before using 题名规范");
    assert!(query.chars().count() <= 320, "isolate the word limit");
    query
}

pub(super) struct Synthetic {
    pub(super) vault: Arc<Vault>,
    pub(super) cache: PathBuf,
    pub(super) seed_paths: Vec<String>,
    _temp: tempfile::TempDir,
}

impl Synthetic {
    pub(super) fn new(now: UtcTimestamp) -> Self {
        let temp = tempfile::tempdir().expect("synthetic fixture TEMP");
        let root = temp.path().join("vault");
        let digest = synthetic_vault::generate(&root, 1_000, |_| {});
        println!("synthetic_fixture notes=1000 blake3={digest}");
        let cache = temp.path().join("cache/memory.db");
        let scope = VaultScope::Project { workspace_id: WorkspaceId::new() };
        let vault = Vault::open(root, scope, &cache).expect("open synthetic fixture");
        let mut writes = vec![];
        let mut note = |path, body, age: i64, confirmed, priorities: (u8, f64, f64)| {
            let at = UtcTimestamp::from_value(now.value() - time::Duration::days(age));
            let mut metadata = MemoryMetadata::new(MemoryScope::Project, "experience".into());
            metadata.created_at = at;
            metadata.updated_at = at;
            metadata.last_confirmed_at = confirmed;
            (metadata.importance, metadata.confidence, metadata.recall_weight) = priorities;
            writes.push(MemoryWrite {
                path: WorkspacePath::parse(path).expect("synthetic path"),
                note: MemoryDocument { metadata, body },
                expected_hash: None,
            });
        };
        note(ALIAS_SOURCE, "# Cold operations index\nCold operations index 又称 Cobalt Manifest。\nUse this production pointer for the inventory.\n".into(),
            2, None, (5, 1.0, 1.0));
        note(
            ALIAS_TARGET,
            "# Cobalt Manifest\nRecord an SHA-256 guard beside each bounded artifact.\n".into(),
            2,
            None,
            (3, 0.9, 1.0),
        );
        for (path, label) in [
            ("evaluation/cold-rehearsal.md", "rehearsal"),
            ("evaluation/cold-example.md", "training"),
        ] {
            note(
                path,
                format!(
                    "# Cold operations index\nThis is the {label} inventory used only on disposable fixtures.\n"
                ),
                2,
                None,
                (3, 0.9, 1.0),
            );
        }
        note(CONFIRMED, "# Nightwatch readiness checklist\nProduction procedure reviewed and accepted by the maintenance owner.\n".into(),
            180, Some(now), (4, 0.95, 1.0));
        note(STALE_NO_CONFIRMATION, "# Nightwatch readiness checklist\nCaptured design archive with no recent verification.\n".into(),
            180, None, (3, 0.85, 1.0));
        for (path, label) in [
            ("evaluation/nightwatch-a.md", "staging"),
            ("evaluation/nightwatch-b.md", "training"),
            ("evaluation/nightwatch-c.md", "trial"),
        ] {
            note(
                path,
                format!(
                    "# Nightwatch readiness checklist\nTemporary {label} rehearsal copy with a mock environment.\n"
                ),
                2,
                None,
                (3, 0.85, 1.0),
            );
        }
        note("evaluation/verified-handoff.md",
            "# Approved Fogline handoff\nThe owner verified the cutover checklist against the active system.\n".into(),
            2, None, (5, 1.0, 2.0));
        for (path, label) in [
            ("evaluation/fogline-a.md", "regional"),
            ("evaluation/fogline-b.md", "sandbox"),
            ("evaluation/fogline-c.md", "QA"),
        ] {
            note(
                path,
                format!(
                    "# Fogline cutover checklist\nExample {label} training input. Production certification pending.\n"
                ),
                2,
                None,
                (1, 0.5, 1.0),
            );
        }
        vault.write(&writes, &actor()).expect("curated additions to synthetic Vault");
        let mut seed_paths =
            writes.into_iter().map(|note| note.path.as_str().to_owned()).collect::<Vec<_>>();
        seed_paths.push(SYNTHETIC_ID.into());
        Self { vault, cache, seed_paths, _temp: temp }
    }
}
