//! A separate differential check using the original set-based matcher. It is intentionally
//! independent of the benchmark: neither implementation's elapsed time is measured here.
use super::*;
use aura_memory_association_core::text::{TextConfig, TextEngine};
use std::collections::BTreeMap;

#[derive(Default)]
struct Reference {
    exact: BTreeSet<String>,
    notes: Vec<BTreeSet<String>>,
    postings: BTreeMap<String, Vec<usize>>,
}

impl Reference {
    fn compare(
        &mut self,
        engine: &TextEngine,
        note: &MemoryDocument,
        eligible: bool,
        query: bool,
    ) -> (bool, bool) {
        if !self.exact.insert(import_body_hash(&note.body)) {
            return (true, true);
        }
        let mut words = BTreeSet::new();
        if let Ok(features) = engine.extract(&note.title(), &note.body) {
            for token in features.tokens {
                let word = token.canonical;
                if word.len() <= 64 && word.chars().nth(1).is_some() {
                    words.insert(word);
                }
                if words.len() == 96 {
                    break;
                }
            }
        }
        let similar = query && self.is_similar(&words);
        if eligible {
            for word in &words {
                let list = self.postings.entry(word.clone()).or_default();
                if list.len() < 384 {
                    list.push(self.notes.len());
                }
            }
            self.notes.push(words);
        }
        (similar, false)
    }

    fn is_similar(&self, words: &BTreeSet<String>) -> bool {
        let mut lists = words.iter().filter_map(|word| self.postings.get(word)).collect::<Vec<_>>();
        lists.sort_by_key(|list| list.len());
        lists.into_iter().take(8).flatten().take(384).collect::<BTreeSet<_>>().into_iter().any(
            |&i| {
                let earlier = &self.notes[i];
                let overlap = earlier.intersection(words).count();
                let union = words.len() + earlier.len() - overlap;
                overlap >= 4 && overlap * 4 >= union * 3
            },
        )
    }
}

fn corpus(total: usize) -> Fixture {
    let fixture = Fixture::new();
    fs::create_dir_all(&fixture.roots.global).expect("Vault");
    for i in 0..total {
        let note = MemoryDocument {
            metadata: MemoryMetadata::new(MemoryScope::Global, "experience".into()),
            body: format!(
                "# Rollout {i}\n生产环境蓝绿部署，预发环境验证回滚。审查数据库迁移和监控报警。\n\
              Rehearse service rollout {i} using staged deployment and rollback verification. \
              Record the evidence with release and incident handoff notes."
            ),
        };
        fs::write(
            fixture.roots.global.join(format!("note-{i:05}.md")),
            render(&note).expect("note"),
        )
        .expect("seed");
    }
    for i in 0..1000 {
        let text = match i {
            0 | 49 | 513 | 985 => "# 手册\n按日期整理每次上线的运行日志。".to_owned(),
            3 => format!("# 合成凭据\n{}{}", "ghp_", "R7z8X3y4".repeat(5)),
            31 => "# Rollout 0\n生产环境蓝绿部署，预发环境验证回滚。审查数据库迁移和监控报警。\n\
              Rehearse service rollout 0 using staged deployment and rollback verification. \
              Record the evidence with release and incident handoff notes."
                .to_owned(),
            _ => format!(
                "# 发布记录 {i}\n在预发环境演练回滚，生产环境蓝绿部署。数据库迁移审查，监控报警写入日志。"
            ),
        };
        fixture.write_aura(&format!("source-{i:04}.md"), text);
    }
    fixture
}

fn check(total: usize) {
    let fixture = corpus(total);
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("Vault");
    let engine = TextEngine::bundled(TextConfig::default()).expect("profile");
    let mut reference = Reference::default();
    let rows = vault.lock().index.files().expect("existing notes");
    let mut slots = MAX_USER_NOTES - rows.len();
    for (path, hash) in rows {
        let path = WorkspacePath::parse(path).expect("valid path");
        let (_, note) = crate::recall::read_current_document(&vault, &path, Some(&hash))
            .expect("read")
            .expect("verified");
        let eligible =
            matches!(note.metadata.status, MemoryStatus::Active | MemoryStatus::Conflicted)
                && aura_secret_scanner::detect_text(&note.body).is_none();
        reference.compare(&engine, &note, eligible, false);
    }
    let cold = fixture.preview(&memory, &vault);
    let cold = vault.import_task(cold.task_id).expect("cold result");
    vault.cancel_import(cold.id).expect("reopen");
    let hot = fixture.preview(&memory, &vault);
    let hot = vault.import_task(hot.task_id).expect("hot result");
    assert_eq!((cold.candidates.len(), hot.candidates.len()), (1000, 1000));
    let mut selected = 0;
    for i in 0..1000 {
        let name = format!("source-{i:04}.md");
        let path = fixture.source.join(&name);
        let bytes = fs::read(&path).expect("source");
        let source = note::parse_aura_native(&bytes).expect("valid Aura v1 synthetic note");
        let note = note::normalize_aura_native(source, &path, MemoryScope::Global, MemoryId::new());
        let secret = aura_secret_scanner::detect_text(&note.body).is_some();
        let (similar, duplicate) = reference.compare(&engine, &note, !secret, true);
        let full = slots == 0;
        let chosen = !full && !secret && !duplicate;
        if chosen {
            slots -= 1;
            selected += 1;
        }
        for candidate in [&cold.candidates[i], &hot.candidates[i]] {
            let row = &candidate.entry;
            assert_eq!(row.index as usize, i);
            assert_eq!(row.name, name);
            assert_eq!(row.title, note.title());
            assert_eq!(candidate.raw_hash, blake3::hash(&bytes).to_hex().as_str());
            assert_eq!(candidate.body_hash, import_body_hash(&note.body));
            assert_eq!(
                (row.similar, row.duplicate, row.credentials, row.selected, row.issue.is_some()),
                (similar, duplicate, secret, chosen, full),
                "vault={total} source={i}"
            );
        }
    }
    println!("IMPORT_PARITY vault={total} cold=1000 warm=1000 selected={selected} mismatches=0");
}

#[test]
#[ignore = "independent differential test against the set-based import matcher"]
fn compare_import_preview_with_the_previous_matcher() {
    for total in [0, 100, MAX_USER_NOTES] {
        check(total);
    }
}
