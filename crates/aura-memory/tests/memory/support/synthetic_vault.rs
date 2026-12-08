use aura_domain_common::{MemoryId, UtcTimestamp};
use aura_memory::{MemoryDocument, MemoryMetadata, MemoryScope, MemoryStatus, render};
use std::{fs, path::Path};

pub const SEED: u64 = 0x4155_5241_4d45_4d30;
pub const BATCH_SIZE: usize = 1_000;
pub const QUERY: &str = "Vault ledger 台账";
pub const EDITED_PATH: &str = "ledger-00001.md";

fn id(ordinal: usize) -> MemoryId {
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&SEED.to_be_bytes());
    bytes[8..].copy_from_slice(&(ordinal as u64).to_be_bytes());
    MemoryId::from_bytes(bytes)
}

pub fn generate(root: &Path, count: usize, batch_written: impl FnMut(usize)) -> String {
    write(root, count, MemoryScope::Project, false, batch_written)
}

/// The same notes, except that every filler line names its note and line. No segment is then
/// shared between notes, so segment deduplication cannot shorten an embedding backfill.
pub fn generate_distinct(root: &Path, count: usize) -> String {
    write(root, count, MemoryScope::Project, true, |_| {})
}

fn write(
    root: &Path,
    count: usize,
    scope: MemoryScope,
    distinct: bool,
    mut batch_written: impl FnMut(usize),
) -> String {
    assert!(matches!(count, 1_000 | 10_000));
    fs::create_dir_all(root).expect("synthetic Vault directory");
    let mut manifest = blake3::Hasher::new();
    let epoch: UtcTimestamp = "2026-09-12T10:00:00Z".parse().expect("fixed cohort date");
    for ordinal in 0..count {
        let random = blake3::hash(&id(ordinal).to_bytes());
        let random = random.as_bytes();
        let category = ["rules", "architecture", "facts", "experience"][usize::from(random[0] % 4)];
        let mut metadata = MemoryMetadata::new(scope, category.into());
        metadata.id = id(ordinal);
        metadata.created_at =
            UtcTimestamp::from_value(epoch.value() + time::Duration::seconds(ordinal as i64));
        metadata.updated_at = metadata.created_at;
        metadata.confidence = 0.5 + f64::from(random[1] % 6) / 10.0;
        metadata.importance = 1 + random[2] % 5;
        metadata.tags = vec!["ledger".into(), category.into()];
        match ordinal % 16 {
            0 => metadata.status = MemoryStatus::Archived,
            2 => metadata.status = MemoryStatus::Forgotten,
            3 | 4 => {
                metadata.status = MemoryStatus::Conflicted;
                let other = if ordinal % 16 == 3 { ordinal + 1 } else { ordinal - 1 };
                metadata.conflicts_with_ids.push(id(other));
            }
            5 => metadata.status = MemoryStatus::Superseded,
            6 => metadata.supersedes_ids.push(id(ordinal - 1)),
            _ => {}
        }
        if ordinal > 0 {
            metadata.related_ids.push(id(ordinal - 1));
        }
        let subject = ["交付复盘", "台账校验", "版本留档", "结果核对"][usize::from(random[3] % 4)];
        let mut body = format!(
            "# Vault ledger / 台账 {ordinal:05}\n\
             Vault ledger 又称 Provision Register。\n\
             本条记录用于{subject}。Reference entry {ordinal:05} for the delivery review.\n"
        );
        for number in 0.. {
            let line = if distinct {
                format!(
                    "复核人应先查看原始记录，再核对结论。 Verify source line {number:02} before using entry {ordinal:05}.\n"
                )
            } else {
                "复核人应先查看原始记录，再核对结论。 Verify the source before using this ledger entry.\n"
                    .to_owned()
            };
            if body.len() + line.len() > 1024 {
                break;
            }
            body.push_str(&line);
        }
        let text = render(&MemoryDocument { metadata, body }).expect("synthetic v1 Markdown");
        let relative = format!("ledger-{ordinal:05}.md");
        fs::write(root.join(&relative), &text).expect("synthetic note");
        manifest.update(relative.as_bytes());
        manifest.update(blake3::hash(text.as_bytes()).as_bytes());
        let written = ordinal + 1;
        if written.is_multiple_of(BATCH_SIZE) {
            batch_written(written);
        }
    }
    manifest.finalize().to_hex().to_string()
}

#[test]
#[ignore = "exports synthetic Vaults for the isolated release desktop probe"]
fn export_release_canvas_vault() {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let fixture = tempfile::Builder::new()
        .prefix("memory-canvas-10000-")
        .tempdir_in(target)
        .expect("disposable desktop fixture");
    let digest = generate(&fixture.path().join(".memories"), 10_000, |_| {});
    let global = write(&fixture.path().join("global"), 10_000, MemoryScope::Global, false, |_| {});
    println!(
        "notes=10000 seed={SEED:#x} manifest_blake3={digest} global_blake3={global} workspace={}",
        fixture.keep().display()
    );
}
