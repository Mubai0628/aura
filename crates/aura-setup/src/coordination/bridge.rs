//! Installed component started with private stdio by Main. Each connection gets a challenge
//! bound to the two Windows process generations and the installed data location.
use super::{
    identity::{Package, Target, parent_of, retained, same_file},
    wire::{self, Question, Reply, STEPS, Step, Ticket, Vote},
};
use crate::host::{Host, SystemHost};
use anyhow::{Context, Result, bail, ensure};
use aura_runtime_contract::BundleNamespace;
use aura_windows_platform::{
    ProcessIdentity, create_secure_byte_pipe_server, named_pipe_client_identity, snapshot_process,
};
use serde::Deserialize;
use std::{
    env,
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    process, thread,
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    net::windows::named_pipe::NamedPipeServer,
    sync::mpsc::{self, Receiver},
    time::timeout,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bootstrap {
    parent: u32,
    namespace: BundleNamespace,
    data_root: PathBuf,
}

fn input() -> Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel(4);
    thread::spawn(move || {
        let mut reader = io::stdin().lock();
        loop {
            let mut line = Vec::new();
            if reader.by_ref().take(65536).read_until(b'\n', &mut line).is_err()
                || line.last() != Some(&b'\n')
                || send.blocking_send(line).is_err()
            {
                return;
            }
        }
    });
    receive
}

fn ask(question: &Question) -> Result<()> {
    let mut stream = io::stdout().lock();
    serde_json::to_writer(&mut stream, question)?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    Ok(())
}

async fn answer(
    pipe: &mut NamedPipeServer,
    lines: &mut Receiver<Vec<u8>>,
    question: &Question,
) -> Result<Reply> {
    ask(question)?;
    loop {
        tokio::select! {
            _ = pipe.read_u8() => bail!("安装程序已断开。"),
            line = lines.recv() => {
                let line = line.context("窗口已关闭。")?;
                let reply: Reply = serde_json::from_slice(&line)?;
                if reply.id == question.id && reply.phase == question.phase {
                    return Ok(reply);
                }
            }
        }
    }
}

async fn serve(
    host: &dyn Host,
    pipe: &mut NamedPipeServer,
    lines: &mut Receiver<Vec<u8>>,
    main: &ProcessIdentity,
    boot: &Bootstrap,
    root: &Path,
    helper: &ProcessIdentity,
) -> Result<bool> {
    let origin = named_pipe_client_identity(pipe)?;
    let requester = retained(&origin)?;
    let target = Target::load(host, root, &boot.namespace)?;
    ensure!(
        same_file(&boot.data_root, &target.data)?
            && same_file(&main.executable_path, &target.desktop)?
            && same_file(&helper.executable_path, &target.helper)?,
        "安装位置、窗口或数据位置不匹配。"
    );
    let (package, _image) = Package::authenticate(&origin.executable_path, &target)?;
    let ticket = Ticket::new(target.digest.clone(), &package, &origin, main);
    wire::send(pipe, &ticket).await?;
    let outcome = timeout(Duration::from_secs(122), async {
        let mut index = 0;
        let mut previous: Option<Reply> = None;
        loop {
            let question: Question = wire::receive(pipe).await?;
            ticket.check(&ticket)?;
            ensure!(
                question == ticket.step(question.phase)
                    && requester.is_running()?
                    && named_pipe_client_identity(pipe)? == origin,
                "退出请求与发起方不匹配。"
            );
            if question.phase == Step::Abort {
                return Ok(false);
            }
            if let Some(reply) = &previous
                && reply.phase == question.phase
            {
                wire::send(pipe, reply).await?;
                continue;
            }
            ensure!(STEPS.get(index) == Some(&question.phase), "退出请求顺序无效。");
            target.recheck(host)?;
            let reply = answer(pipe, lines, &question).await?;
            wire::send(pipe, &reply).await?;
            if reply.result != Vote::Ok {
                // DisconnectNamedPipe discards unread replies. Give the client time to receive
                // the concrete reason for refusing before the next meeting can be accepted.
                let _ = timeout(Duration::from_secs(3), pipe.read_u8()).await;
                return Ok(false);
            }
            if reply.phase == Step::Commit {
                return Ok(true);
            }
            previous = Some(reply);
            index += 1;
        }
    })
    .await;
    if matches!(outcome, Ok(Ok(true))) {
        return Ok(true);
    }
    ask(&ticket.step(Step::Abort))?;
    outcome?
}

async fn listen(endpoint: &str, reconnecting: bool) -> Result<NamedPipeServer> {
    // Dropping a server can leave its final overlapped read pending until the
    // runtime dispatches the completion. Never join a different server's pipe.
    let until = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        match create_secure_byte_pipe_server(endpoint, true) {
            Err(error)
                if reconnecting
                    && error.kind() == io::ErrorKind::PermissionDenied
                    && tokio::time::Instant::now() < until =>
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            result => return result.context("无法创建本次安装的独占退出通道。"),
        }
    }
}

async fn run(host: &dyn Host) -> Result<()> {
    let mut lines = input();
    let input = timeout(Duration::from_secs(10), lines.recv()).await?.context("缺少父进程。")?;
    let boot: Bootstrap = serde_json::from_slice(&input)?;
    let main = snapshot_process(boot.parent)?;
    let desktop = retained(&main)?;
    let helper = snapshot_process(process::id())?;
    parent_of(&main, &helper)?;
    let path = env::current_exe()?;
    let root = path.ancestors().nth(3).context("安装助手位置无效。")?;
    let endpoint = wire::endpoint(&main);
    let mut reconnecting = false;
    while desktop.is_running()? {
        // A cancelled exchange can leave an EOF queued on Tokio's reader.
        // Start a fresh, exclusively owned instance for the next installer.
        let mut pipe = listen(&endpoint, reconnecting).await?;
        loop {
            tokio::select! {
                connected = pipe.connect() => {connected?; break;}
                line = lines.recv() => {
                    if line.is_none() {return Ok(());}
                }
            }
        }
        let served = serve(host, &mut pipe, &mut lines, &main, &boot, root, &helper).await;
        #[cfg(test)]
        if let Err(error) = &served {
            eprintln!("isolated setup connection: {error:#}");
        }
        if matches!(served, Ok(true)) {
            // Keep the successful reply readable until Setup has consumed it and closed its end.
            let _ = timeout(Duration::from_secs(3), pipe.read_u8()).await;
            break;
        }
        pipe.disconnect()?;
        reconnecting = true;
    }
    Ok(())
}

pub fn run_bridge() -> Result<()> {
    run_for(&SystemHost)
}

pub(crate) fn run_for(host: &dyn Host) -> Result<()> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(run(host))
}
