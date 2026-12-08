use super::*;

fn stored_effect(f: &Fixture, id: ToolCallId) -> SideEffectStateV1 {
    let store = f.service().broker.lock().expect("Broker journal");
    aura_persistence_v2::tool::execution::call(store.database.connection(), id)
        .expect("persisted call")
        .result
        .expect("terminal receipt")
        .side_effect_state
}

#[tokio::test]
async fn batch_effect_records_full_partial_and_no_effect_with_the_original_item_results() {
    let yes = |name: &str| json!({"body":format!("# {name}"),"confirm_new":true});
    let no = || json!({"body":"# Fictional draft","changes":"n987"});
    for (items, expected, states) in [
        (
            vec![yes("Violet"), yes("Saffron")],
            SideEffectStateV1::FullyApplied,
            ["applied", "applied"],
        ),
        (vec![yes("Ochre"), no()], SideEffectStateV1::PartiallyApplied, ["applied", "rejected"]),
        (
            vec![json!({"body":"# Indigo\n","confirm_new":true}), json!({"body":"# Indigo\n"})],
            SideEffectStateV1::PartiallyApplied,
            ["applied", "similar"],
        ),
        (vec![no(), no()], SideEffectStateV1::NoEffect, ["rejected", "rejected"]),
    ] {
        let f = Fixture::with_exposure(PermissionMode::WorkspaceReadWrite, TOOLS).await;
        let batch = f.admit(&[("memory.create", json!({"scope":"project","items":items}))]);
        let id = batch.batch.calls[0].tool_call_id;
        f.execute(batch).await;
        let shown = f.output(id);
        let rows = shown["entries"].as_array().expect("per-item receipt");
        assert_eq!(rows.len(), states.len());
        for (row, state) in rows.iter().zip(states) {
            assert_eq!(row["state"], state);
        }
        assert_eq!(stored_effect(&f, id), expected);
    }
}

#[tokio::test]
async fn batch_effect_keeps_an_indeterminate_write_unknown_in_the_broker_receipt() {
    let f = Fixture::with_exposure(PermissionMode::WorkspaceReadWrite, TOOLS).await;
    let batch = f.admit(&[(
        "memory.update",
        json!({"scope":"project","items":[{"reference":"n1","body":"# Ochre"}]}),
    )]);
    let id = batch.batch.calls[0].tool_call_id;
    let directory = f
        .service()
        .broker
        .memory()
        .roots()
        .cache
        .with_file_name("memory-association-control")
        .join("references");
    std::fs::create_dir_all(&directory).expect("temporary reference ledger");
    std::fs::write(directory.join(format!("{}.v1.json", f.turn.session_id)), b"{")
        .expect("unreadable ledger");
    f.execute_rejecting(batch).await;
    assert_eq!(stored_effect(&f, id), SideEffectStateV1::Unknown);
}
