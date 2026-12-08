use super::*;
use std::time::Instant;

#[test]
#[ignore = "reports import preview time separately from fixture generation and seeding"]
fn measure_preview_of_one_thousand_sources_at_vault_capacity() {
    let fixture = Fixture::new();
    fs::create_dir_all(&fixture.roots.global).expect("synthetic Vault directory");
    for i in 0..MAX_USER_NOTES {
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
        fixture.write(
            &format!("source-{i:04}.md"),
            format!("# 发布记录 {i}\n在预发环境演练回滚，生产环境蓝绿部署。数据库迁移审查，监控报警写入日志。"),
        );
    }
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("index synthetic Vault before measuring");
    assert_eq!(vault.status().expect("Vault status").valid, MAX_USER_NOTES as u64);

    for round in 1..=3 {
        let start = Instant::now();
        let preview = fixture.preview(&memory, &vault);
        let elapsed = start.elapsed();
        assert_eq!(preview.total, 1_000);
        println!(
            "IMPORT_PREPARE vault=10000 sources=1000 round={round} elapsed_ms={:.2}",
            elapsed.as_secs_f64() * 1_000.0
        );
        vault.cancel_import(preview.task_id).expect("passive cleanup outside timing");
    }
}
