//! Cross-process installer evidence against a FolderHost. No real installation, registry, or
//! credential service is used. The child releases the file itself after reading its parent's vote.
use super::*;
use aura_windows_platform::{
    create_secure_byte_pipe_server, named_pipe_client_identity, named_pipe_server_identity,
    open_secure_byte_pipe_client, retain_process, snapshot_process,
};
use std::{
    env,
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

const PARENT: &str = "AURA_TEST_INSTALLER_PARENT";
const TOKEN: &str = "AURA_TEST_INSTALLER_NONCE";

fn pipe(token: &ReleaseBundleId) -> String {
    format!(r"\\.\pipe\Aura.Test.Installer.{token}")
}

#[tokio::test]
#[ignore = "child role entered only by the isolated release test"]
async fn reader() -> anyhow::Result<()> {
    let token = env::var(TOKEN)?.parse::<ReleaseBundleId>()?;
    let parent = snapshot_process(env::var(PARENT)?.parse()?)?;
    let path = env::current_dir()?.join(install::UNINSTALLER);
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(path)?;
    let mut connection = open_secure_byte_pipe_client(&pipe(&token))?;
    assert_eq!(named_pipe_server_identity(&connection)?, parent);
    connection.write_u64(snapshot_process(std::process::id())?.creation_time_100ns).await?;
    assert_eq!(timeout(Duration::from_secs(45), connection.read_u8()).await??, 1);
    drop(held);
    connection.write_u8(1).await?;
    Ok(())
}

#[tokio::test]
async fn installer_exit_waits_for_the_identified_child_to_release_the_real_program()
-> anyhow::Result<()> {
    let work = Work::new();
    let setup = work.release("0.4.3");
    work.install(&setup, None, false)?;
    let root = work.root();
    let before = work.state();
    let token = ReleaseBundleId::new();
    let mut pipe = create_secure_byte_pipe_server(&pipe(&token), true)?;
    let mut child = Command::new(env::current_exe()?)
        .args(["--exact", "tests::installer_process::reader", "--ignored", "--nocapture"])
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .env(TOKEN, token.to_string())
        .env(PARENT, std::process::id().to_string())
        .current_dir(&root)
        .spawn()?;
    let reader = retain_process(child.id())?;
    timeout(Duration::from_secs(20), pipe.connect()).await??;
    let peer = named_pipe_client_identity(&pipe)?;
    assert_eq!(peer, *reader.identity());
    assert!(reader.same_logon()?);
    assert_eq!(timeout(Duration::from_secs(10), pipe.read_u64()).await??, peer.creation_time_100ns);
    let rebuilt = work.release("0.4.3");
    let refused =
        work.install(&rebuilt, None, false).expect_err("an independent reader is still alive");
    assert!(refused.is::<install::FolderInUse>(), "{refused:#}");
    assert!(reader.is_running()?);
    assert_eq!(work.state(), before);
    pipe.write_u8(1).await?;
    assert_eq!(timeout(Duration::from_secs(10), pipe.read_u8()).await??, 1);
    assert!(child.wait()?.success());
    assert!(!reader.is_running()?);
    work.install(&rebuilt, None, false)?;
    assert_ne!(work.state().release_descriptor, before.release_descriptor);
    Ok(())
}
