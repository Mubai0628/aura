use super::*;
use std::time::{Duration, Instant};

fn seed(total: usize) -> Fixture {
    let fixture = Fixture::new();
    fs::create_dir_all(&fixture.roots.global).expect("synthetic Vault directory");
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
            render(&note).expect("synthetic Markdown"),
        )
        .expect("synthetic note");
    }
    for i in 0..1_000 {
        fixture.write_aura(
            &format!("source-{i:04}.md"),
            format!("# 发布记录 {i}\n在预发环境演练回滚，生产环境蓝绿部署。数据库迁移审查，监控报警写入日志。"),
        );
    }
    fixture
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn check_rows(vault: &Vault, task: ArtifactId) -> String {
    let receipt = vault.import_task(task).expect("saved preview");
    let mut hasher = blake3::Hasher::new();
    for (i, candidate) in receipt.candidates.iter().enumerate() {
        let row = &candidate.entry;
        assert_eq!(row.index, i as u32);
        assert_eq!(row.name, format!("source-{i:04}.md"));
        let bytes = fs::read(&candidate.path).expect("source bytes");
        assert_eq!(blake3::hash(&bytes).to_hex().as_str(), candidate.raw_hash);
        hasher.update(
            &serde_json::to_vec(&(
                &row.name,
                &row.title,
                row.similar,
                row.duplicate,
                row.credentials,
                row.selected,
                &row.issue,
                &candidate.raw_hash,
                &candidate.body_hash,
            ))
            .expect("classification"),
        );
    }
    hasher.finalize().to_hex().to_string()
}

fn measure(fixture: &Fixture, total: usize, rounds: usize, changed: bool) {
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("index synthetic Vault before measuring");
    assert_eq!(vault.status().expect("Vault status").valid, total as u64);
    let mut original = None;
    for round in 1..=rounds {
        let scenario = if changed && round > 1 {
            if total == 0 {
                fixture
                    .write_aura("source-0999.md", format!("# 导入前更新\n复核第 {round} 份说明。"));
            } else {
                let path = fixture.roots.global.join("note-00000.md");
                let mut note =
                    crate::parse(&fs::read_to_string(&path).expect("fixture")).expect("parse");
                note.body = format!("# Update {round}\nRehearse release rollback independently.");
                fs::write(path, render(&note).expect("revised note")).expect("single edit");
            }
            "single"
        } else if round == 1 {
            "cold"
        } else {
            "warm"
        };
        let start = Instant::now();
        let mut preview = memory
            .prepare_import(&vault, &fixture.request())
            .expect("enumeration")
            .task
            .expect("task");
        let manifest = start.elapsed();
        let mut first = None;
        let mut page = None;
        let mut steps = 0;
        while preview.phase == MemoryImportPhase::Scanning {
            preview = memory
                .scan_import(&vault, preview.task_id, 0)
                .expect("next batch")
                .task
                .expect("task");
            let checked = preview.checked.unwrap_or(preview.total);
            if checked > 0 {
                first.get_or_insert(start.elapsed());
            }
            if checked >= PAGE as u32 {
                page.get_or_insert(start.elapsed());
            }
            steps += 1;
        }
        let elapsed = start.elapsed();
        assert_eq!(preview.total, 1_000);
        let digest = check_rows(&vault, preview.task_id);
        if scenario != "single" {
            assert_eq!(original.get_or_insert(digest.clone()), &digest);
        }
        let counters = aura_windows_platform::current_process_working_set().expect("memory");
        let start = Instant::now();
        vault.cancel_import(preview.task_id).expect("stop completed preview");
        let cancel = start.elapsed();
        let state = vault.import_lock.lock().expect("preview measurements");
        let m = &state.metrics;
        println!(
            "IMPORT_PREPARE vault={total} sources=1000 scenario={scenario} round={round} elapsed_ms={:.2} manifest_ms={:.2} first_ms={:.2} page_ms={:.2} cancel_ms={:.2} steps={steps} enum_ms={:.2} sync_ms={:.2} read_ms={:.2} validate_ms={:.2} tokenize_ms={:.2} index_ms={:.2} compare_ms={:.2} persist_ms={:.2} reused={} cache_bytes={} rss={} peak_rss={} classification={digest}",
            ms(elapsed),
            ms(manifest),
            ms(first.expect("first row")),
            ms(page.expect("first page")),
            ms(cancel),
            ms(m.enumerate),
            ms(m.synchronize),
            ms(m.read),
            ms(m.validate),
            ms(m.tokenize),
            ms(m.index),
            ms(m.compare),
            ms(m.persist),
            m.reused,
            m.cache_bytes,
            counters.working_set_bytes,
            counters.peak_working_set_bytes
        );
    }
    for round in 1..=3 {
        let task =
            memory.prepare_import(&vault, &fixture.request()).expect("reopen").task.expect("task");
        let view =
            memory.scan_import(&vault, task.task_id, 0).expect("first batch").task.expect("task");
        assert_eq!(view.phase, MemoryImportPhase::Scanning);
        let start = Instant::now();
        vault.cancel_import(view.task_id).expect("cancel during scan");
        println!("IMPORT_CANCEL vault={total} round={round} elapsed_ms={:.2}", ms(start.elapsed()));
        assert_eq!(vault.status().expect("no writes").valid, total as u64);
    }
}

#[test]
#[ignore = "reports import preview time separately from fixture generation and seeding"]
fn measure_preview_of_one_thousand_sources_at_vault_capacity() {
    measure(&seed(MAX_USER_NOTES), MAX_USER_NOTES, 4, false);
}

#[test]
#[ignore = "compares cold, warm and single-change previews on independent Vaults"]
fn measure_preview_of_one_thousand_sources_across_vault_sizes() {
    for size in [0, 100, MAX_USER_NOTES] {
        let fixture = seed(size);
        if size != MAX_USER_NOTES {
            measure(&fixture, size, 4, false);
        }
        measure(&fixture, size, 4, true);
    }
}
