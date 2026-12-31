use super::*;
use aura_domain_common::{ContentHash, ContentHashAlgorithm};
use aura_runtime_contract::ReleaseIdentity;

fn state() -> Result<ActiveInstallState> {
    Ok(ActiveInstallState {
        active: "0.4.3".into(),
        previous: None,
        pending: None,
        last_known_good: Some("0.4.3".into()),
        data_location: None,
        release_descriptor: ReleaseDescriptor {
            bundle_namespace: "aura.desktop.test.exit-transaction".parse()?,
            identity: ReleaseIdentity {
                release_bundle_id: ReleaseBundleId::new(),
                component_manifest_hash: ContentHash::new(
                    ContentHashAlgorithm::Sha256,
                    "99".repeat(32),
                )?,
            },
        },
    })
}

fn folder(root: &Path, content: &[u8]) -> Result<()> {
    fs::create_dir_all(root.join("versions/0.4.3"))?;
    fs::write(root.join("versions/0.4.3/Aura.exe"), content)?;
    fs::write(root.join("AuraLauncher.exe"), content)?;
    fs::write(root.join("Uninstall Aura.exe"), content)?;
    Ok(())
}

#[test]
fn installer_exit_after_publication_recovers_exactly_once_on_either_side_of_the_pointer()
-> Result<()> {
    for published in [false, true] {
        let install = tempfile::tempdir()?;
        let root = install.path();
        let staging = root.join(".staging-fixture");
        folder(root, b"before")?;
        folder(&staging, b"after")?;
        let before = state()?;
        let after = state()?;
        install_state::write(root, &before)?;
        let transaction = stage(root, &staging, "0.4.3", &after)?;
        for (index, name) in entries("0.4.3")?.iter().take(3).enumerate() {
            fs::rename(root.join(name), transaction.backup(root, index))?;
            fs::rename(staging.join(name), root.join(name))?;
        }
        if published {
            install_state::write(root, &after)?;
        }
        recover(root)?;
        recover(root)?;
        let expected = if published { b"after".as_slice() } else { b"before".as_slice() };
        assert_eq!(fs::read(root.join("versions/0.4.3/Aura.exe"))?, expected);
        assert_eq!(fs::read(root.join("AuraLauncher.exe"))?, expected);
        assert_eq!(fs::read(root.join("Uninstall Aura.exe"))?, expected);
        assert_eq!(install_state::read(root)?, if published { after } else { before });
        assert!(!root.join(RECORD).exists());
    }
    Ok(())
}

#[test]
fn installer_exit_preserves_the_backup_on_an_unrelated_pointer_or_replaced_file() -> Result<()> {
    let install = tempfile::tempdir()?;
    let root = install.path();
    let staging = root.join(".staging-fixture");
    folder(root, b"before")?;
    folder(&staging, b"after")?;
    let before = state()?;
    install_state::write(root, &before)?;
    let transaction = stage(root, &staging, "0.4.3", &state()?)?;
    let launcher = root.join("AuraLauncher.exe");
    fs::rename(&launcher, transaction.backup(root, 1))?;
    fs::write(&launcher, b"unrelated")?;
    install_state::write(root, &state()?)?;
    assert!(recover(root).is_err());
    install_state::write(root, &before)?;
    assert!(recover(root).is_err());
    assert_eq!(fs::read(&launcher)?, b"unrelated");
    assert_eq!(fs::read(transaction.backup(root, 1))?, b"before");
    assert!(root.join(RECORD).is_file());
    Ok(())
}
