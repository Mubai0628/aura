use super::MemoryFixture;
use serde_json::Value;
use std::{fs, path::PathBuf};

pub(super) const GREETING_NOTE: &str = "user/greeting-preference.md";
pub(super) const GREETING_NAME: &str = "棉汀鹟";

pub(super) fn seed_standing_greeting(fixture: &MemoryFixture) -> PathBuf {
    fixture.seed_global();
    let path = fixture.app.execution.journal.memory().roots().global.join(GREETING_NOTE);
    let original = fs::read_to_string(&path).expect("isolated preference note");
    let marked =
        original.replacen("schema_version: 1", "schema_version: 1\naura_applies: always", 1);
    assert_ne!(marked, original);
    fs::write(&path, marked).expect("mark fixture note");
    path
}

pub(super) fn stable_instructions(request: &Value) -> &str {
    let message = &request["messages"][0];
    assert_eq!(message["role"], "system", "loopback Chat instruction role");
    let instructions = message["content"].as_str().expect("system instructions");
    instructions.split_once("<Current-Task-State>").map_or(instructions, |(stable, _)| stable)
}
