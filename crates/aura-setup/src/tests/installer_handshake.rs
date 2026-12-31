//! The installed files and caller are copies of this test image. Only the desktop's
//! JSON votes, the Core work and the per-user registration store are substitutes.
//! Discovery, image verification, the bridge, pipes and replacement use the real code.
use super::*;
use crate::coordination::{self, Meeting};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    env,
    io::{BufRead, BufReader, Read},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{atomic::AtomicBool, mpsc},
    thread,
    time::{Duration, Instant},
};

const CHILD: &str = "tests::installer_handshake::endpoint";
const OLD: &str = "0.4.2";
const NEXT: &str = "0.4.3";

fn start(program: &Path, host: &FolderHost) -> Result<Child> {
    Ok(Command::new(program)
        .args(["--exact", CHILD, "--ignored", "--nocapture"])
        .creation_flags(0x0800_0000)
        .current_dir(&host.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?)
}

fn wait(child: Child) -> Result<()> {
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "child status {:?}: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout)
    );
    Ok(())
}

fn await_flag(host: &FolderHost, flag: &str) -> Result<()> {
    let start = Instant::now();
    while !host.root.join(flag).is_file() {
        ensure!(start.elapsed() < Duration::from_secs(30), "fixture phase missing: {flag}");
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

fn desktop(host: &FolderHost) -> Result<()> {
    let folder = env::current_exe()?.parent().context("desktop path")?.to_owned();
    let mut writer = start(&folder.join("aura-core.exe"), host)?;
    let mut bridge = start(&folder.join("aura-setup.exe"), host)?;
    let mut input = bridge.stdin.take().context("bridge stdin")?;
    writeln!(
        input,
        "{}",
        json!({
            "parent":std::process::id(),
            "data_root":default_locations(host).data_root,
            "namespace":namespace()
        })
    )?;
    let output = bridge.stdout.take().context("bridge stdout")?;
    // Ignore libtest's preamble. A stalled test does not keep the other images alive.
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(std::io::Result::ok) {
            if let Some(from) = line.find('{')
                && tx.send(line[from..].to_owned()).is_err()
            {
                break;
            }
        }
    });
    let mut seen = Vec::new();
    let mut first_id = None;
    for expected in ["inspect", "intent", "abort", "inspect", "intent", "save", "commit"] {
        let message = rx.recv_timeout(Duration::from_secs(45))?;
        let q: Value = serde_json::from_str(&message)?;
        ensure!(
            q["phase"] == expected && q["version"] == NEXT && q["action"] == "install",
            "expected {expected} after {seen:?}, got {message}"
        );
        let id = q["id"].as_str().context("request identity")?;
        if let Some(first) = &first_id {
            ensure!((first == id) == (seen.len() < 3), "request identity not rotated");
        } else {
            first_id = Some(id.to_owned());
        }
        seen.push(expected);
        if expected == "abort" {
            fs::write(host.root.join("veto"), b"resumed")?;
            continue;
        }
        let vote = if seen.len() == 2 { "cancelled" } else { "ok" };
        writeln!(
            input,
            "{}",
            json!({"id":id,"phase":expected,"result":vote,
            "windows":2,"drafts":1,"work":0,"waiting":1})
        )?;
    }
    drop(input);
    wait(bridge)?;
    writer.stdin.take().context("core signal")?.write_all(&[1])?;
    wait(writer)?;
    fs::write(host.root.join("trace"), seen.join(","))?;
    Ok(())
}

fn installer(host: &FolderHost) -> Result<()> {
    let setup = env::current_exe()?;
    let mut archive = payload::open_in_program(&setup)?;
    let release = install::read_release(&mut archive)?;
    let plan = install::plan(host, &release, None)?;
    ensure!(
        plan.root.canonicalize()? == host.default_root(&namespace())?.canonicalize()?
            && plan.root.canonicalize()?.starts_with(host.root.canonicalize()?)
    );
    let initial = aura_launcher::read_install_state(&plan.root)?;
    let cancelled = AtomicBool::new(false);
    // The child process may still be loading when the setup executable starts.
    let deadline = Instant::now() + Duration::from_secs(30);
    let probe = || -> Result<Meeting> {
        loop {
            match Meeting::probe(host, &plan, &release) {
                Err(e)
                    if Instant::now() < deadline
                        && (e.to_string().contains("当前版本不支持协调退出")
                            || e.downcast_ref::<std::io::Error>()
                                .is_some_and(|io| io.raw_os_error() == Some(231))) =>
                {
                    thread::sleep(Duration::from_millis(30));
                }
                result => return result,
            }
        }
    };
    {
        let mut first = probe()?;
        ensure!((first.summary.windows, first.summary.drafts, first.summary.waiting) == (2, 1, 1));
        let veto = first.prepare(host, &cancelled).expect_err("one window refused");
        ensure!(veto.to_string().contains("已取消退出"), "{veto:#}");
    }
    await_flag(host, "veto")?;
    ensure!(aura_launcher::read_install_state(&plan.root)? == initial);
    let mut next = probe()?;
    coordination::preflight(&mut archive, &release, &plan, &next.target)?;
    next.prepare(host, &cancelled)?;
    ensure!(!host.running_in(&plan.root)?.is_empty());
    ensure!(aura_launcher::read_install_state(&plan.root)? == initial);
    next.confirm(host)?;
    coordination::released(host, &plan, &release, &next.target)?;
    ensure!(host.root.join("trace").is_file());
    drop(next);
    install::install(
        host,
        &setup,
        &mut archive,
        &release,
        &plan,
        &Options { desktop_shortcut: false, while_running: false },
        &mut |_, _| {},
    )?;
    Ok(())
}

#[test]
#[ignore = "participant in the isolated native installer exchange"]
fn endpoint() -> Result<()> {
    let exe = env::current_exe()?;
    let host = FolderHost { root: env::current_dir()? };
    let sandbox = host.root.parent().context("sandbox")?;
    ensure!(
        sandbox.canonicalize()?.starts_with(env::temp_dir().canonicalize()?)
            && exe.canonicalize()?.starts_with(sandbox.canonicalize()?)
            && host.root.ends_with("host")
            && sandbox.join("fixture").is_file(),
        "missing setup sandbox"
    );
    match exe.file_name().and_then(|value| value.to_str()) {
        Some("aura-setup.exe") => coordination::run_test_bridge(&host),
        Some("aura-core.exe") => {
            let mut byte = [0u8];
            std::io::stdin().read_exact(&mut byte)?;
            ensure!(byte[0] == 1);
            Ok(())
        }
        Some("Aura.exe") => desktop(&host),
        Some("Aura-Setup-0.4.3.exe") => installer(&host),
        _ => anyhow::bail!("unexpected test component"),
    }
}

#[test]
fn installer_exit_roundtrip_refusal_then_update_waits_for_the_native_bridge() -> Result<()> {
    let work = Work::new();
    fs::write(work.folder.path().join("fixture"), b"isolated")?;
    let binary = fs::read(env::current_exe()?)?;
    fs::write(work.stub(), &binary)?;
    let initial = work.release_from(OLD, Some(&binary));
    work.install(&initial, None, false)?;
    let host = work.host();
    let data = default_locations(&host).data_root;
    fs::create_dir_all(&data)?;
    fs::write(data.join("fixture-note"), b"untouched")?;
    let later = work.release_from(NEXT, Some(&binary));
    let main = start(&work.root().join("versions").join(OLD).join("Aura.exe"), &host)?;
    let request = wait(start(&later, &host)?);
    let closed = wait(main);
    request?;
    closed?;
    assert_eq!(
        fs::read_to_string(host.root.join("trace"))?,
        "inspect,intent,abort,inspect,intent,save,commit"
    );
    assert_eq!(work.state().active, OLD);
    assert_eq!(work.state().pending.as_deref(), Some(NEXT));
    assert_eq!(fs::read(data.join("fixture-note"))?, b"untouched");
    assert!(host.running_in(&work.root())?.is_empty());
    Ok(())
}
