use super::*;

fn seed() -> TestMemory {
    let f = TestMemory::new();
    let dir = &f.memory.roots().global;
    fs::create_dir_all(dir.join("cedar")).expect("create notes directory");
    for (file, body, tag, date) in [
        ("cedar/current.md", "# 月报题名\n更正 B，使用 2025 年的青杉规范。", "cedar", "03"),
        ("青杉.md", "# Other\n只有名字命中。", "other", "04"),
        ("tagged.md", "# 交付方法\n补充步骤。", "青杉", "05"),
        ("both-青杉.md", "# 青杉\n更正 C", "other", "06"),
        ("same-text.md", "# 青杉\n更正 C", "other", "07"),
        ("scope.md", "# 青杉\n无关的归档流程。", "other", "08"),
        ("x.md", "# Overlap\n青杉正在处理其他项目，未改标题。", "other", "09"),
    ] {
        let mut metadata = MemoryMetadata::new(MemoryScope::Global, "rule".into());
        metadata.created_at = format!("2026-01-{date}T12:00:00Z").parse().expect("creation date");
        metadata.updated_at = format!("2026-02-{date}T13:00:00Z").parse().expect("update date");
        metadata.tags = vec![tag.into()];
        let data =
            crate::render(&MemoryDocument { metadata, body: body.into() }).expect("render note");
        fs::write(dir.join(file), data).expect("write note");
    }
    f.memory.global_vault().expect("open global vault");
    f
}

fn query(f: &TestMemory, queries: Value) -> Value {
    f.tool("memory.search", json!({"scope":"global","queries":queries}))["results"].clone()
}

fn paths(group: &Value) -> Vec<&str> {
    let mut names = group["hits"]
        .as_array()
        .expect("query results")
        .iter()
        .map(|x| x["path"].as_str().expect("hit path"))
        .collect::<Vec<_>>();
    names.sort_unstable();
    names
}

#[test]
fn requires_nonempty_fields_on_every_item_before_publishing_numbers() {
    let f = seed();
    for invalid in [
        json!({"scope":"global","query":"青杉"}),
        json!({"scope":"global","queries":[]}),
        json!({"scope":"global","queries":[{"query":"青杉"}]}),
        json!({"scope":"global","queries":[{"fields":[],"query":"青杉"}]}),
        json!({"scope":"global","queries":[{"fields":["all"],"query":"青杉"}]}),
        json!({"scope":"global","queries":[{"fields":["body"],"query":"   "}]}),
        json!({"scope":"global","queries":[{"fields":["filename"],"query":"青杉"},{"fields":["updated_at"],"query":"2026-02-29"}]}),
        json!({"scope":"global","queries":[{"fields":["tag"],"query":"cedar","limit":0}]}),
        json!({"scope":"global","queries":[{"fields":["body"],"query":"青杉","include_inactive":true}]}),
        json!({"scope":"global","queries":[{"fields":["body"],"query":"青杉","status":"any"}]}),
        json!({"scope":"global","queries":[{"fields":["body"],"query":"青杉"},{"fields":["body"],"query":"更正","subject":{"query":"青杉"}}]}),
        json!({"scope":"global","queries":[{"fields":["title"],"query":"月报","subject":{"fields":[],"query":"青杉"}}]}),
        json!({"scope":"global","queries":[{"fields":["title"],"query":"月报","subject":{"fields":["tag","tag"],"query":"青杉"}}]}),
        json!({"scope":"global","queries":[{"fields":["title"],"query":"月报","subject":{"fields":["created_at"],"query":"2025-02-29"}}]}),
    ] {
        assert!(
            f.memory.invoke_native("memory.search", &invalid, &f.workspace, &f.actor).is_err(),
            "accepted {invalid}"
        );
    }
    assert!(
        f.memory.references.resolve(f.actor.session_id.expect("fixture session"), "n1").is_err()
    );
}

#[test]
fn each_query_selects_its_own_state_with_no_history_by_default() {
    let f = TestMemory::new();
    fs::create_dir_all(&f.memory.roots().global).expect("create global vault");
    let mut queries = vec![json!({"fields":["body"],"query":"cloudpine"})];
    let states = [
        MemoryStatus::Active,
        MemoryStatus::Conflicted,
        MemoryStatus::Archived,
        MemoryStatus::Superseded,
        MemoryStatus::Forgotten,
    ];
    for (index, status) in states.into_iter().enumerate() {
        let mut metadata = MemoryMetadata::new(MemoryScope::Global, "rule".into());
        metadata.status = status;
        let data = crate::render(&MemoryDocument { metadata, body: "# Shared\ncloudpine".into() })
            .expect("render status fixture");
        fs::write(f.memory.roots().global.join(format!("{index}.md")), data)
            .expect("write status fixture");
        queries.push(json!({"fields":["body"],"query":"cloudpine","status":status,"limit":1}));
    }
    f.memory.global_vault().expect("open global vault");
    let groups = query(&f, json!(queries));
    assert_eq!(paths(&groups[0]), ["0.md", "1.md"]);
    for (index, status) in states.into_iter().enumerate() {
        let group = &groups[index + 1];
        assert_eq!(paths(group), [format!("{index}.md")]);
        assert_eq!(group["hits"][0]["metadata"]["status"], json!(status));
        assert_eq!(group["more"], false);
        assert_eq!(group["incomplete"], false);
    }
}

#[test]
fn fields_keep_date_name_and_tag_noise_out_of_text_and_each_other() {
    let f = seed();
    let rows = query(
        &f,
        json!([
            {"fields":["body"],"query":"2026"},
            {"fields":["body"],"query":"青杉 更正 B"},
            {"fields":["filename"],"query":"青杉"},
            {"fields":["tag"],"query":"青杉"},
            {"fields":["filename"],"query":"cedar"},
            {"fields":["created_at"],"query":"2026-01-03"},
            {"fields":["updated_at"],"query":"2026-01"},
            {"fields":["updated_at"],"query":"2026-02-04"},
            {"fields":["body"],"query":"2025"},
            {"fields":["body"],"query":"青杉 不存在"}
        ]),
    );
    assert_eq!(rows.as_array().expect("result groups").len(), 10);
    for i in [0, 4, 6, 9] {
        assert!(paths(&rows[i]).is_empty(), "{i} {:?}", rows[i]);
    }
    assert_eq!(paths(&rows[1]), ["cedar/current.md"]);
    assert_eq!(paths(&rows[2]), ["both-青杉.md", "青杉.md"]);
    assert_eq!(paths(&rows[3]), ["tagged.md"]);
    assert_eq!(paths(&rows[5]), ["cedar/current.md"]);
    assert_eq!(paths(&rows[7]), ["青杉.md"]);
    assert_eq!(paths(&rows[8]), ["cedar/current.md"]);
    let direct = &rows[1]["hits"][0];
    assert_eq!(direct["matches"][0]["field"], "body");
    assert!(
        direct["matches"][0]["evidence"].as_str().expect("body match evidence").contains("更正 B")
    );
    assert_eq!(rows[5]["hits"][0]["matches"][0]["field"], "created_at");
    assert_eq!(rows[5]["hits"][0]["reference"], direct["reference"]);
    assert_eq!(
        f.read(direct["reference"].as_str().expect("direct reference"))["path"],
        "cedar/current.md"
    );
    assert!(!rows[2].to_string().contains("只有名字命中"));
    assert!(
        rows.as_array().expect("result groups").iter().all(|group| group["incomplete"] == false)
    );
}

#[test]
fn combined_fields_report_all_causes_once_and_filter_before_limit() {
    let f = seed();
    let rows = query(
        &f,
        json!([
            {"fields":["filename","body","tag"],"query":"青杉","limit":10},
            {"fields":["body"],"query":"青杉 更正 B","limit":1},
            {"fields":["body"],"query":"更正","limit":1},
            {"fields":["tag"],"query":"cedar","category":"other"}
        ]),
    );
    let first = rows[0]["hits"].as_array().expect("first result hits");
    assert_eq!(first.len(), 7);
    let both =
        first.iter().find(|v| v["path"] == "both-青杉.md").expect("note matching both fields");
    let reasons = both["matches"]
        .as_array()
        .expect("matching fields")
        .iter()
        .map(|m| m["field"].as_str().expect("field name"))
        .collect::<Vec<_>>();
    assert_eq!(reasons, ["filename", "body"]);
    assert_eq!(paths(&rows[1]), ["cedar/current.md"]);
    assert_eq!(rows[1]["more"], false);
    assert_eq!(rows[2]["more"], true);
    assert!(paths(&rows[3]).is_empty());
    assert!(first.iter().all(|v| v.get("related").is_none()));
}

#[test]
fn no_cross_field_token_join_and_no_silent_retry_as_a_generic_search() {
    let f = seed();
    let groups = query(
        &f,
        json!([
            {"fields":["title","body","filename"],"query":"current 青杉"},
            {"fields":["body","updated_at"],"query":"2026-02-03"},
            {"fields":["tag"],"query":"CEDAR"},
            {"fields":["last_confirmed_at"],"query":"2026"},
            {"fields":["title"],"query":"其他项目"},
            {"fields":["body"],"query":"其他项目"},
            {"fields":["body"],"query":"\" OR *"},
        ]),
    );
    for i in [0, 2, 3, 4, 6] {
        assert!(paths(&groups[i]).is_empty(), "{i} {:?}", groups[i]);
    }
    assert_eq!(paths(&groups[1]), ["cedar/current.md"]);
    assert_eq!(groups[1]["hits"][0]["matches"][0]["field"], "updated_at");
    assert_eq!(paths(&groups[5]), ["x.md"]);
    for bad in [
        json!([{"fields":["body","body"],"query":"x"}]),
        json!([{"fields":["title"],"query":"x","limit":101},{"fields":["tag"],"query":"blue"}]),
        json!([{"fields":["body"],"query":" ".repeat(257)}]),
        json!([{"fields":["title"],"query":"x","category":" "}]),
    ] {
        assert!(
            f.memory
                .invoke_native(
                    "memory.search",
                    &json!({"scope":"global","queries":bad}),
                    &f.workspace,
                    &f.actor
                )
                .is_err()
        );
    }
}

#[test]
fn sweep_queries_are_rejected_before_any_group_can_issue_numbers() {
    let f = seed();
    for invalid in [
        json!({"fields":["body"],"query":"#","limit":100}),
        json!({"fields":["body","tag","title"],"query":"  ### \t ---  "}),
        json!({"fields":["body"],"query":"```","category":"rule"}),
        json!({"fields":["body"],"query":"* ** __ ~~~ > | []()"}),
        json!({"fields":["filename"],"query":".MD","status":"active"}),
        json!({"fields":["filename","body"],"query":"*.md"}),
        json!({"fields":["filename"],"query":".markdown"}),
        json!({"fields":["filename"],"query":".md","subject":{"fields":["body"],"query":"#"}}),
    ] {
        let args = json!({"scope":"global","queries":[{"fields":["tag"],"query":"cedar"},invalid]});
        let result = f.memory.invoke_native("memory.search", &args, &f.workspace, &f.actor);
        assert!(matches!(result, Err(MemoryError::Invalid(_))), "accepted {args}");
    }
    assert!(
        f.memory.references.resolve(f.actor.session_id.expect("fixture session"), "n1").is_err()
    );
}

#[test]
fn qualified_markers_and_real_stem_fragments_are_searchable_without_extension_noise() {
    let f = seed();
    let rows = query(
        &f,
        json!([
            {"fields":["body"],"query":"#","subject":{"fields":["tag"],"query":"cedar"}},
            {"fields":["filename"],"query":".md","subject":{"fields":["title"],"query":"月报"}},
            {"fields":["title"],"query":"月报","subject":{"fields":["body"],"query":"#"}},
            {"fields":["filename"],"query":"md"},
            {"fields":["filename"],"query":"m"},
            {"fields":["filename"],"query":"d"},
            {"fields":["filename","body"],"query":"md"},
            {"fields":["body"],"query":"更正","subject":{"fields":["filename"],"query":"m"}}
        ]),
    );
    for i in [0, 1, 2] {
        assert_eq!(paths(&rows[i]), ["cedar/current.md"]);
    }
    assert!(paths(&rows[3]).is_empty());
    assert_eq!(paths(&rows[4]), ["same-text.md"]);
    assert_eq!(paths(&rows[5]), ["tagged.md"]);
    assert!(paths(&rows[6]).is_empty());
    assert_eq!(paths(&rows[7]), ["same-text.md"]);
}

#[test]
fn changing_a_literal_is_an_independent_lookup_and_does_not_expand_an_empty_one() {
    let f = TestMemory::new();
    let dir = &f.memory.roots().global;
    fs::create_dir_all(dir).expect("create global vault");
    for (file, body, tag) in [
        ("report-b.md", "# 月报题名\n更正 B。", "当前"),
        ("folio-format.md", "# 另一项目\n报告统一用 PDF。", "其他"),
        ("document-style.md", "# 青杉\n页脚规范见 C# 条目 #12。", "当前"),
    ] {
        let mut metadata = MemoryMetadata::new(MemoryScope::Global, "rule".into());
        metadata.tags = vec![tag.into()];
        let data =
            crate::render(&MemoryDocument { metadata, body: body.into() }).expect("render note");
        fs::write(dir.join(file), data).expect("write note");
    }
    f.memory.global_vault().expect("open global vault");
    let rows = query(
        &f,
        json!([
            {"fields":["body","title","tag"],"query":"月报 青杉 交付"},
            {"fields":["body","title","tag"],"query":"月报 格式 模板"},
            {"fields":["body","title"],"query":"月报"},
            {"fields":["body","title"],"query":"报告"},
            {"fields":["body"],"query":"报告","subject":{"fields":["tag"],"query":"当前"}},
            {"fields":["body"],"query":"C# #12"},
            {"fields":["filename"],"query":"report-b.md"},
            {"fields":["body"],"query":"# 月报"}
        ]),
    );
    for i in [0, 1, 4] {
        assert!(paths(&rows[i]).is_empty());
    }
    for i in [2, 6, 7] {
        assert_eq!(paths(&rows[i]), ["report-b.md"]);
    }
    assert_eq!(paths(&rows[3]), ["folio-format.md"]);
    assert_eq!(rows[3]["hits"][0]["matches"][0]["field"], "body");
    assert_eq!(paths(&rows[5]), ["document-style.md"]);
    let independent = query(&f, json!([{"fields":["body"],"query":"报告"}]));
    assert_eq!(independent[0], rows[3]);
}

#[test]
fn typed_subject_qualifies_only_the_same_note_before_limits_and_keeps_unqualified_search() {
    let f = seed();
    let groups = query(
        &f,
        json!([
            {"fields":["body"],"query":"更正","subject":{"fields":["tag","filename"],"query":"cedar"},"limit":1},
            {"fields":["body"],"query":"更正","subject":{"fields":["filename"],"query":"青杉"},"limit":1},
            {"fields":["body"],"query":"更正","subject":{"fields":["tag"],"query":"青杉"}},
            {"fields":["body"],"query":"更正","subject":{"fields":["title","filename"],"query":"青杉"}},
            {"fields":["body"],"query":"更正"},
            {"fields":["tag"],"query":"cedar","subject":{"fields":["updated_at"],"query":"2026-02-03"}}
        ]),
    );
    assert_eq!(paths(&groups[0]), ["cedar/current.md"]);
    assert_eq!(groups[0]["more"], false);
    assert_eq!(groups[0]["hits"][0]["matches"][0]["field"], "body");
    assert_eq!(
        groups[0]["hits"][0]["subject_matches"],
        json!([{"field":"tag","evidence":"cedar"}])
    );
    assert_eq!(paths(&groups[1]), ["both-青杉.md"]);
    assert_eq!(groups[1]["hits"][0]["subject_matches"][0]["field"], "filename");
    assert!(paths(&groups[2]).is_empty());
    assert_eq!(paths(&groups[3]), ["both-青杉.md", "same-text.md"]);
    assert_eq!(paths(&groups[4]), ["both-青杉.md", "cedar/current.md", "same-text.md"]);
    assert!(groups[4]["hits"][0].get("subject_matches").is_none());
    assert_eq!(paths(&groups[5]), ["cedar/current.md"]);
    assert_eq!(groups[5]["hits"][0]["reference"], groups[0]["hits"][0]["reference"]);
}

#[test]
fn budgets_are_shared_by_verified_hits_and_never_publish_displaced_references() {
    let f = TestMemory::new();
    fs::create_dir_all(&f.memory.roots().global).expect("create global vault");
    for n in 0..105 {
        let mut metadata = MemoryMetadata::new(MemoryScope::Global, "rule".into());
        metadata.updated_at = "2026-10-10T12:00:00Z".parse().expect("update date");
        metadata.created_at = metadata.updated_at;
        let qualifier = if n < 2 { " uncommon" } else { "" };
        let data = crate::render(&MemoryDocument {
            metadata,
            body: format!("# Rule {n}\njoint{qualifier}"),
        })
        .expect("render numbered note");
        fs::write(f.memory.roots().global.join(format!("{n:03}.md")), data)
            .expect("write numbered note");
    }
    f.memory.global_vault().expect("open global vault");
    let q = |term: &str, limit: u32| json!({"fields":["body"],"query":term,"limit":limit});
    let many = query(
        &f,
        json!([
            q("joint", 100),
            q("absent", 100),
            q("uncommon", 20),
            q("joint", 100),
            q("joint", 100)
        ]),
    );
    for (i, (count, more)) in
        [(33, true), (0, false), (2, false), (33, true), (32, true)].into_iter().enumerate()
    {
        let group = &many[i];
        assert_eq!(paths(group).len(), count);
        assert_eq!(group["more"], more);
        assert_eq!(group["incomplete"], false);
        if count > 0 {
            assert_eq!(group["hits"][0]["path"], "000.md");
            assert_eq!(group["hits"][0]["reference"], many[0]["hits"][0]["reference"]);
            assert_eq!(group["hits"][count - 1]["path"], format!("{:03}.md", count - 1));
        }
    }
    let session = f.actor.session_id.expect("fixture session");
    assert!(f.memory.references.resolve(session, "n33").is_ok());
    assert!(f.memory.references.resolve(session, "n34").is_err());
    let sparse = query(&f, json!(vec![q("uncommon", 20); 6]));
    assert_eq!(sparse.as_array().expect("sparse result groups").len(), 6);
    for group in sparse.as_array().expect("sparse result groups") {
        assert_eq!(paths(group), ["000.md", "001.md"]);
        assert_eq!(group["more"], false);
    }
}

#[test]
fn evidence_covers_distant_matches_and_preserves_the_original_spelling() {
    let f = TestMemory::new();
    let body = format!(
        "# 计划\n{}Bridge-Token，{}深港校验{}",
        "长".repeat(301),
        "İ🌊".repeat(400),
        "尾".repeat(380)
    );
    f.create(&body, json!({}));
    let rows = query(&f, json!([{"fields":["body"],"query":"bridge-token 深港"}]));
    let proof = rows[0]["hits"][0]["matches"][0]["evidence"].as_str().expect("literal evidence");
    assert!(proof.contains("Bridge-Token") && proof.contains("深港"), "{proof}");
    assert!(proof.chars().count() < 440);
}
