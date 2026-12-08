//! The embedding space names `WORKER_NUMERICS` rather than the release, so a change that could
//! alter a vector must fail here until it states whether that revision is bumped.
use aura_memory_domain::embedding_worker::WORKER_NUMERICS;

/// FNV-1a of `inference.rs` with line endings removed. When it changes, bump the revision in
/// `WORKER_NUMERICS` if vectors for the same model package can differ, then record the new value.
const INFERENCE_SOURCE: u64 = 0x8a99_4681_5169_e7c2;

#[test]
fn worker_numerics_name_the_locked_inference_bindings() {
    let lock = include_str!("../../../Cargo.lock");
    for name in ["ort", "tokenizers"] {
        let pinned = format!("{name}={}", locked_version(lock, name));
        assert!(
            WORKER_NUMERICS.split(';').any(|part| part == pinned),
            "{pinned} is locked but WORKER_NUMERICS is {WORKER_NUMERICS}"
        );
    }
}

#[test]
fn inference_code_changes_restate_the_worker_numerics() {
    let digest = fnv1a(&include_str!("inference.rs").replace('\r', ""));
    assert_eq!(
        digest, INFERENCE_SOURCE,
        "inference.rs changed: bump the revision in WORKER_NUMERICS if vectors can differ, \
         then record {digest:#018x}"
    );
}

fn locked_version<'a>(lock: &'a str, name: &str) -> &'a str {
    let header = format!("name = \"{name}\"");
    let versions = lock
        .split("[[package]]")
        .filter(|block| block.lines().any(|line| line.trim() == header))
        .filter_map(|block| {
            block
                .lines()
                .find_map(|line| line.trim().strip_prefix("version = \"")?.strip_suffix('"'))
        })
        .collect::<Vec<_>>();
    assert_eq!(versions.len(), 1, "exactly one locked {name}: {versions:?}");
    versions[0]
}

fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}
