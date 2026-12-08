use super::*;

impl TestMemory {
    /// The global notes' file names, in order.
    fn names(&self) -> Vec<String> {
        let folder = self._root.path().join("global/experience");
        let mut names: Vec<_> = fs::read_dir(folder)
            .expect("saved notes")
            .map(|entry| entry.expect("note file").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

#[test]
fn a_new_note_is_filed_under_its_heading_or_else_its_first_sentence() {
    let f = TestMemory::new();
    for body in
        ["# 灯带接线\n卧室灯带接在二号继电器。", "窗帘电机用低速档。高速档会卡住。", "[[灯带接线]]"]
    {
        let created = f.create(body, json!({"confirm_new":true}));
        assert_eq!(created["entries"][0]["state"], "applied");
    }
    assert_eq!(f.names(), ["未命名记忆.md", "灯带接线.md", "窗帘电机用低速档.md"]);
}

#[test]
fn a_new_heading_renames_the_note_and_leaves_its_file_where_it_is() {
    let f = TestMemory::new();
    f.create("# 灯带接线\n卧室灯带接在二号继电器。", json!({}));
    let updated = f.tool(
        "memory.update",
        json!({"scope":"global","items":[
            {"reference":"n1","body":"# 灯带改接三号继电器\n卧室灯带接在三号继电器。"}
        ]}),
    );
    assert_eq!(updated["entries"][0]["state"], "applied");
    assert_eq!(f.names(), ["灯带接线.md"]);
    let read = f
        .memory
        .global_vault()
        .expect("global Vault")
        .read_path(&WorkspacePath::parse("experience/灯带接线.md").expect("note path"))
        .expect("the same file");
    assert_eq!(crate::shown_title(&read.note), "灯带改接三号继电器");
}
