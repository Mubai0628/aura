use super::*;

fn redo(tree: &Checkout, plan: &Plan, names: &[&str]) -> Result<AgentChangeRestore> {
    let mut command = serde_json::to_value(tree.request(plan, names))?;
    command["reapply"] = true.into();
    Ok(serde_json::from_value(command)?)
}

#[test]
fn create_change_delete_round_trip_reopens_and_rejects_stale_or_wrong_direction() -> Result<()> {
    let tree = Checkout::new()?;
    tree.edit("old.md", "before\n")?;
    tree.edit("gone.md", "keep this\n")?;
    tree.record(
        &[("old.md", Some("after\n")), ("added.md", Some("created\n")), ("gone.md", None)],
        true,
    )?;
    let names = ["added.md", "gone.md", "old.md"];
    let initial = tree.read()?;
    let rollback = tree.request(&initial, &names);
    let restored = tree.apply(&rollback)?;
    assert!(restored.entries.iter().all(|e| e.kind == Kind::Restored));
    assert!(!tree.root.path().join("added.md").exists());
    let refreshed = tree.read()?;
    for row in &refreshed.rows {
        assert_eq!(serde_json::to_value(&row.entry)?["can_reapply"], true);
        assert!(!row.entry.can_restore);
    }
    assert!(tree.apply(&tree.request(&refreshed, &names)).is_err());
    let command = redo(&tree, &refreshed, &names)?;
    let reapplied = tree.apply(&command)?;
    assert!(reapplied.entries.iter().all(|e| e.can_restore));
    assert_eq!(fs::read_to_string(tree.root.path().join("added.md"))?, "created\n");
    assert_eq!(fs::read_to_string(tree.root.path().join("old.md"))?, "after\n");
    assert!(!tree.root.path().join("gone.md").exists());
    assert!(tree.apply(&command).is_err());
    assert!(tree.apply(&rollback).is_err());
    let again = tree.read()?;
    tree.apply(&tree.request(&again, &["old.md"]))?;
    assert_eq!(fs::read_to_string(tree.root.path().join("old.md"))?, "before\n");
    assert!(!tree.root.path().join(".git/index").exists());
    Ok(())
}

#[test]
fn reapply_keeps_separate_edits_and_refuses_replaced_files() -> Result<()> {
    let tree = Checkout::new()?;
    tree.edit("draft.md", "start\n1\n2\n3\n4\nend\n")?;
    tree.record(
        &[("draft.md", Some("agent\n1\n2\n3\n4\nend\n")), ("new.md", Some("made\n"))],
        true,
    )?;
    tree.edit("draft.md", "agent\n1\n2\n3\n4\nuser\n")?;
    let plan = tree.read()?;
    tree.apply(&tree.request(&plan, &["draft.md", "new.md"]))?;
    assert_eq!(fs::read_to_string(tree.root.path().join("draft.md"))?, "start\n1\n2\n3\n4\nuser\n");
    let preview = tree.read()?;
    let both = redo(&tree, &preview, &["new.md", "draft.md"])?;
    tree.edit("new.md", "other writer")?;
    assert!(tree.apply(&both).is_err());
    let after = tree.read()?;
    assert!(tree.apply(&redo(&tree, &after, &["new.md"])?).is_err());
    tree.apply(&redo(&tree, &after, &["draft.md"])?)?;
    assert_eq!(fs::read_to_string(tree.root.path().join("draft.md"))?, "agent\n1\n2\n3\n4\nuser\n");
    assert_eq!(fs::read_to_string(tree.root.path().join("new.md"))?, "other writer");
    Ok(())
}

#[test]
fn chronological_range_rolls_back_repeated_writes_once_and_only_selected_paths() -> Result<()> {
    let mut tree = Checkout::new()?;
    let first = tree.turn;
    tree.edit("note.txt", "original\n")?;
    tree.record(&[("note.txt", Some("draft\n"))], true)?;
    tree.turn = TurnTaskId::new();
    tree.record(&[("note.txt", Some("final\n")), ("keep.txt", Some("leave me"))], true)?;
    let chain = [first, tree.turn];
    let plan = tree.reloaded().plan(&tree.resolver, &chain, &[])?;
    let mut rollback = tree.request(&plan, &["note.txt"]);
    rollback.since_user_event_id = Some(EventId::new());
    rollback.confirmed_through = Some(tree.turn);
    rollback.turn_task_id = first;
    let result = tree.apply_to(&chain, &rollback)?;
    assert_eq!(fs::read_to_string(tree.root.path().join("note.txt"))?, "original\n");
    assert_eq!(fs::read_to_string(tree.root.path().join("keep.txt"))?, "leave me");
    let again = tree.reloaded().plan(&tree.resolver, &chain, &[])?;
    assert_eq!(result.revision, again.preview.revision);
    let command = redo(&tree, &again, &["note.txt"])?;
    tree.apply_to(&chain, &command)?;
    assert_eq!(fs::read_to_string(tree.root.path().join("note.txt"))?, "final\n");
    Ok(())
}

#[test]
fn editing_an_earlier_message_skips_a_later_turn_that_is_already_undone() -> Result<()> {
    let mut tree = Checkout::new()?;
    let first = tree.turn;
    tree.edit("note.txt", "original\n")?;
    tree.record(&[("note.txt", Some("first\n"))], true)?;
    tree.turn = TurnTaskId::new();
    tree.record(&[("note.txt", Some("draft\n"))], true)?;
    tree.record(&[("note.txt", Some("second\n"))], true)?;
    tree.apply(&tree.request(&tree.read()?, &["note.txt"]))?;
    let chain = [first, tree.turn];
    let plan = tree.reloaded().plan(&tree.resolver, &chain, &[])?;
    let preview = &plan.preview.entries[0];
    assert!(preview.can_restore, "the first turn is still applied: {preview:?}");
    assert!(preview.diff.contains("-first") && preview.diff.contains("+original"));
    let mut command = tree.request(&plan, &["note.txt"]);
    command.since_user_event_id = Some(EventId::new());
    command.confirmed_through = Some(tree.turn);
    command.turn_task_id = first;
    let result = tree.apply_to(&chain, &command)?;
    assert!(result.entries[0].can_reapply);
    assert_eq!(fs::read_to_string(tree.root.path().join("note.txt"))?, "original\n");
    tree.turn = first;
    let earlier = tree.read()?;
    tree.apply(&redo(&tree, &earlier, &["note.txt"])?)?;
    assert_eq!(fs::read_to_string(tree.root.path().join("note.txt"))?, "first\n");
    Ok(())
}

#[test]
fn an_undone_tail_cannot_authorize_a_replacement_with_the_same_bytes() -> Result<()> {
    let mut tree = Checkout::new()?;
    let first = tree.turn;
    tree.edit("a.txt", "start")?;
    tree.record(&[("a.txt", Some("one"))], true)?;
    tree.turn = TurnTaskId::new();
    tree.record(&[("a.txt", Some("two"))], true)?;
    tree.apply(&tree.request(&tree.read()?, &["a.txt"]))?;
    fs::rename(tree.root.path().join("a.txt"), tree.root.path().join("other.txt"))?;
    tree.edit("a.txt", "one")?;
    let plan = tree.reloaded().plan(&tree.resolver, &[first, tree.turn], &[])?;
    assert!(!plan.preview.entries[0].can_restore && !plan.preview.entries[0].can_reapply);
    Ok(())
}

#[test]
fn a_new_write_after_undo_composes_with_the_earlier_active_turn() -> Result<()> {
    let mut tree = Checkout::new()?;
    let first = tree.turn;
    tree.edit("a.txt", "start")?;
    tree.record(&[("a.txt", Some("one"))], true)?;
    tree.turn = TurnTaskId::new();
    let second = tree.turn;
    tree.record(&[("a.txt", Some("two"))], true)?;
    tree.apply(&tree.request(&tree.read()?, &["a.txt"]))?;
    tree.turn = TurnTaskId::new();
    tree.record(&[("a.txt", Some("three"))], true)?;
    let turns = [first, second, tree.turn];
    let plan = tree.reloaded().plan(&tree.resolver, &turns, &[])?;
    let mut command = tree.request(&plan, &["a.txt"]);
    command.since_user_event_id = Some(EventId::new());
    command.confirmed_through = Some(tree.turn);
    command.turn_task_id = first;
    let restored = tree.apply_to(&turns, &command)?;
    assert!(restored.entries[0].can_reapply);
    assert_eq!(fs::read_to_string(tree.root.path().join("a.txt"))?, "start");
    let next = tree.reloaded().plan(&tree.resolver, &turns, &[])?;
    tree.apply_to(&turns, &redo(&tree, &next, &["a.txt"])?)?;
    assert_eq!(fs::read_to_string(tree.root.path().join("a.txt"))?, "three");
    Ok(())
}

#[test]
fn reapply_never_overwrites_a_same_content_replacement_or_overlapping_edits() -> Result<()> {
    let tree = Checkout::new()?;
    tree.edit("a.md", "before\n")?;
    tree.edit("b.md", "before\n")?;
    tree.record(&[("a.md", Some("after\n")), ("b.md", Some("after\n"))], true)?;
    tree.apply(&tree.request(&tree.read()?, &["a.md", "b.md"]))?;
    let original = tree.read()?;
    fs::rename(tree.root.path().join("a.md"), tree.root.path().join("saved.md"))?;
    tree.edit("a.md", "before\n")?;
    tree.edit("b.md", "manual\n")?;
    assert!(tree.apply(&redo(&tree, &original, &["a.md"])?).is_err());
    let now = tree.read()?;
    assert!(now.rows.iter().all(|r| !r.entry.can_restore && !r.entry.can_reapply));
    for name in ["a.md", "b.md"] {
        assert!(tree.apply(&redo(&tree, &now, &[name])?).is_err());
    }
    assert_eq!(fs::read_to_string(tree.root.path().join("a.md"))?, "before\n");
    assert_eq!(fs::read_to_string(tree.root.path().join("b.md"))?, "manual\n");
    Ok(())
}

#[test]
fn a_reapply_interrupted_before_publication_is_explicit_and_revision_bound() -> Result<()> {
    let tree = Checkout::new()?;
    tree.record(&[("file.txt", Some("file body"))], true)?;
    tree.apply(&tree.request(&tree.read()?, &["file.txt"]))?;
    let ready = tree.read()?;
    let stale = redo(&tree, &ready, &["file.txt"])?;
    tree.ledger.mark(&ready.rows[0], &ready.preview.revision, None)?;
    let pending = tree.read()?;
    assert_eq!(pending.rows[0].entry.kind, Kind::Interrupted);
    assert!(pending.rows[0].entry.can_reapply);
    assert!(tree.apply(&stale).is_err());
    assert!(tree.apply(&tree.request(&pending, &["file.txt"])).is_err());
    tree.apply(&redo(&tree, &pending, &["file.txt"])?)?;
    assert_eq!(fs::read_to_string(tree.root.path().join("file.txt"))?, "file body");
    Ok(())
}
