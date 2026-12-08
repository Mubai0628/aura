use aura_memory_domain::{
    MAX_NOTE_BYTES, MemoryDocument, MemoryMetadata, MemoryScope, MemoryStatus, parse, render,
    replace_status,
};

#[test]
fn a_valid_full_size_active_note_can_be_forgotten_without_changing_its_body() {
    let note = MemoryDocument {
        metadata: MemoryMetadata::new(MemoryScope::Global, "rules".into()),
        body: "# Folio\n".into(),
    };
    let mut source = render(&note).expect("ordinary Markdown");
    source.push_str(&"a".repeat(MAX_NOTE_BYTES - source.len()));
    let before = parse(&source).expect("valid at the published size limit");
    let forgotten = replace_status(&source, MemoryStatus::Forgotten).expect("forget valid note");
    let after = parse(&forgotten).expect("reopen forgotten note");
    assert_eq!(after.metadata.status, MemoryStatus::Forgotten);
    assert_eq!(after.body, before.body);
    assert!(parse(&(source + "x")).is_err(), "active data cannot consume the reserve");
    assert!(parse(&(forgotten + "x")).is_err(), "only the status spelling may grow");
}
