use super::*;

#[test]
fn a_late_upgrade_cannot_replace_another_installers_waiting_trial() {
    let work = Work::new();
    work.install(&work.release("0.4.2"), None, false).expect("install previous version");
    let later = work.release("0.4.4");
    let host = work.host();
    let mut archive = payload::open_in_program(&later).expect("read test installer payload");
    let release = install::read_release(&mut archive).expect("read upgrade version");
    let plan = install::plan(&host, &release, None).expect("prepare install plan");
    work.install(&work.release("0.4.3"), None, false).expect("upgrade after planning");
    let before = work.state();
    let result = install::install(
        &host,
        &later,
        &mut archive,
        &release,
        &plan,
        &Options { desktop_shortcut: false, while_running: false },
        &mut |_, _| {},
    );
    assert!(result.is_err(), "the approved plan no longer names the same state");
    assert_eq!(work.state(), before);
    assert!(!work.root().join("versions/0.4.4").exists());
}

#[test]
fn an_unavailable_uninstaller_rolls_back_the_version_launcher_and_pointer() {
    use std::os::windows::fs::OpenOptionsExt;
    let work = Work::new();
    let setup = work.release("0.4.3");
    work.install(&setup, None, false).expect("install target");
    let before = work.state();
    let root = work.root();
    let original = root.join("versions/0.4.3/local-only");
    fs::write(&original, b"kept").expect("seed unrelated data");
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(root.join(install::UNINSTALLER))
        .expect("open without delete sharing");
    let rebuilt = work.release("0.4.3");
    assert!(work.install(&rebuilt, None, false).is_err());
    assert_eq!(work.state(), before);
    assert_eq!(fs::read(&original).expect("read surviving file"), b"kept");
    assert_eq!(
        fs::read(root.join(payload::LAUNCHER)).expect("unchanged launcher"),
        b"launcher 0.4.3"
    );
    assert!(!root.join(aura_launcher::replacement::RECORD).exists());
    drop(held);
    work.install(&rebuilt, None, false).expect("repair after release");
    assert_ne!(work.state().release_descriptor, before.release_descriptor);
}

#[test]
fn repair_and_upgrade_keep_moved_data_and_another_installation_intact() {
    use aura_data_location::{DataMarker, point_at, write_marker};
    let work = Work::new();
    let other = Work::new();
    let other_setup = other.release("0.4.3");
    other.install(&other_setup, None, false).expect("install other copy");
    let other_state = other.state();
    let setup = work.release("0.4.3");
    work.install(&setup, None, false).expect("install target");
    let moved = work.folder.path().join("isolated");
    fs::create_dir_all(moved.join("data")).expect("create moved data");
    fs::create_dir_all(default_locations(&work.host()).fixed_root).expect("create namespace");
    write_marker(&moved, &DataMarker::new(namespace())).expect("write data marker");
    point_at(&work.host().roots().expect("data roots"), &namespace(), &moved)
        .expect("point to moved data");
    let mut active = work.state();
    active.data_location = Some(moved.display().to_string());
    aura_launcher::write_install_state(&work.root(), &active).expect("publish active installation");
    let canaries =
        ["data/draft", "data/attachments", "data/approval", "data/vault", "data/profile"];
    for name in canaries {
        fs::write(moved.join(name), name).expect("seed application data");
    }
    work.install(&setup, None, false).expect("repair");
    work.install(&work.release("0.4.4"), None, false).expect("update");
    assert_eq!(work.state().data_location, Some(moved.display().to_string()));
    assert_eq!(work.state().pending.as_deref(), Some("0.4.4"));
    assert_eq!(other.state(), other_state);
    for name in canaries {
        assert_eq!(fs::read_to_string(moved.join(name)).expect("read moved data"), name);
    }
}
