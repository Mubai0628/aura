use super::*;
use aura_config::AuraPaths;
use aura_domain_common::{ContentHash, IpcChannelId, RuntimeInstanceId};
use serde_json::json;
use std::fs;

#[test]
fn import_requires_preview_and_acceptance_on_the_same_vault() {
    let root = tempfile::tempdir().expect("isolated memory");
    let settings = SettingsFacade::open(AuraPaths::from_roots(
        root.path().join("config"),
        root.path().join("data"),
    ))
    .expect("isolated settings");
    let memory =
        MemoryService::new(VaultRoots::new(root.path().join("notes"), root.path().join("cache")));
    let source = root.path().join("example.txt");
    let meta = MemoryMetadata::new(MemoryScope::Global, "experience".into());
    let doc =
        MemoryDocument { metadata: meta, body: "# External notebook\nA synthetic import.".into() };
    let rendered = render(&doc).expect("valid Aura v1 note");
    let bytes = rendered.as_bytes();
    fs::write(&source, bytes).expect("external source");
    let authority = || RequestAuthority {
        authority: AuthenticatedConfigurationChannelIdentity {
            core_runtime_instance_id: RuntimeInstanceId::new(),
            authenticated_main_runtime_instance_id: RuntimeInstanceId::new(),
            authenticated_channel_id: IpcChannelId::new(),
        },
        command: Some(CommandInvocationId::new()),
    };
    let call = |method, input| run(&memory, &settings, None, authority(), method, input);
    let vault = json!({"scope":"global","workspace_id":null});
    let selected =
        call("memory.import.prepare", json!({"vault":vault,"kind":"files","paths":[source]}))
            .expect("Core previews Main's selection");
    let task = &selected["task"]["task_id"];
    assert_eq!(selected["task"]["phase"], "scanning");
    assert_eq!(selected["task"]["entries"][0]["selected"], false);
    assert!(
        call(
            "memory.import.confirm",
            json!({"vault":vault,"task_id":task,"include":[],"exclude":[]})
        )
        .is_err()
    );
    let preview =
        call("memory.import.advance", json!({"vault":vault,"task_id":task,"scan_after":0}))
            .expect("preview the one file in an empty vault without accepting the import");
    assert_eq!(&preview["task"]["task_id"], task);
    assert_eq!(preview["task"]["phase"], "preview");
    assert_eq!(preview["task"]["entries"][0]["selected"], true);
    assert!(!memory.roots().global.exists());
    assert!(call("memory.import.advance", json!({"vault":vault,"task_id":task})).is_err());
    let missing_project = json!({"scope":"project","workspace_id":WorkspaceId::new()});
    assert!(
        call(
            "memory.import.confirm",
            json!({"vault":missing_project,"task_id":task,"include":[],"exclude":[]})
        )
        .is_err()
    );
    call("memory.import.confirm", json!({"vault":vault,"task_id":task,"include":[],"exclude":[]}))
        .expect("confirm import");
    let late_scan =
        call("memory.import.advance", json!({"vault":vault,"task_id":task,"scan_after":0}))
            .expect("late scan only reads the current state");
    assert_eq!(late_scan["task"]["phase"], "running");
    assert_eq!(late_scan["task"]["imported"], 0);
    let saved =
        call("memory.import.advance", json!({"vault":vault,"task_id":task})).expect("write batch");
    assert_eq!(saved["task"]["phase"], "complete");
    assert_eq!(saved["task"]["imported"], 1);
    let file = fs::read(&source).expect("source still present");
    assert_eq!(ContentHash::sha256(bytes), ContentHash::sha256(&file));
    let history = memory.global_vault().expect("Vault").history(None, 10).expect("history");
    assert_eq!(history.iter().filter(|event| event.action == "import").count(), 1);
}
