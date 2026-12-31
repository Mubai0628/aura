use super::*;

#[tokio::test]
async fn project_walk_separates_memory_before_limits_but_explicit_paths_are_readable() {
    let f = Fixture::with_exposure_setup(
        PermissionMode::ReadOnly,
        &["fs.search", "fs.find", "fs.read"],
        |root| {
            for dir in [".memories/rules", ".memories-export", "nested/.memories", "src"] {
                std::fs::create_dir_all(root.join(dir)).expect("create fixture directory");
                std::fs::write(root.join(dir).join("signal.md"), format!("needle-742 {dir}"))
                    .expect("write search fixture");
            }
        },
    )
    .await;
    let pattern = json!({"kind":"literal","text":"needle-742"});
    let batch = f.admit(&[
        ("fs.search", json!({"pattern":pattern,"limit":3})),
        ("fs.find", json!({"file_names":["signal.md"],"limit":3})),
        ("fs.search", json!({"pattern":pattern,"root":".memories"})),
        ("fs.find", json!({"file_names":["signal.md"],"path":".memories/rules"})),
        ("fs.read", json!({"path":".memories/rules/signal.md"})),
        ("fs.search", json!({"pattern":pattern,"path_glob":".memories/**/*.md"})),
    ]);
    let ids = batch.batch.calls.iter().map(|c| c.tool_call_id).collect::<Vec<_>>();
    f.execute(batch).await;
    let rows = ids.into_iter().map(|id| f.output(id)).collect::<Vec<_>>();
    let paths = |i: usize| {
        rows[i]["matches"]
            .as_array()
            .expect("visible matches")
            .iter()
            .map(|m| m["path"].as_str().expect("search result path").to_owned())
            .collect::<Vec<_>>()
    };
    for i in [0, 1] {
        assert_eq!(
            paths(i),
            [".memories-export/signal.md", "nested/.memories/signal.md", "src/signal.md"],
            "{}",
            rows[i]
        );
    }
    for i in [2, 3, 5] {
        assert_eq!(paths(i), [".memories/rules/signal.md"], "{}", rows[i]);
    }
    assert_eq!(rows[4]["text"], "needle-742 .memories/rules");
}
