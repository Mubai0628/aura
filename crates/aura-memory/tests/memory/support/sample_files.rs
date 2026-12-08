use std::{fs, path::Path};

pub const SAMPLE_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/memory/samples");

pub fn copy_sample_vault(name: &str, target: &Path) {
    let source = Path::new(SAMPLE_ROOT).join(name);
    for category in fs::read_dir(source).expect("fixed Vault categories") {
        let category = category.expect("fixture category");
        let destination = target.join(category.file_name());
        fs::create_dir_all(&destination).expect("temporary fixture category");
        for note in fs::read_dir(category.path()).expect("fixed Vault notes") {
            let note = note.expect("fixture note");
            fs::copy(note.path(), destination.join(note.file_name())).expect("copy sample note");
        }
    }
}
