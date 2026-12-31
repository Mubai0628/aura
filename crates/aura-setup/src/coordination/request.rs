use super::{
    identity::{Package, Target, parent_of, retained, same_file},
    wire::{self, Reply, Step, Ticket, Vote},
};
use crate::{
    host::Host,
    install::{Plan, Release},
};
use anyhow::{Context, Result, bail, ensure};
use aura_windows_platform::{
    ProcessIdentity, RetainedProcess, child_process_identities, named_pipe_server_identity,
    open_secure_byte_pipe_client, snapshot_process,
};
use std::{
    collections::BTreeSet,
    io, process,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use tokio::{net::windows::named_pipe::NamedPipeClient, runtime::Runtime, time::timeout};

#[derive(Default)]
pub(crate) struct Summary {
    pub windows: u32,
    pub drafts: u32,
    pub work: u32,
    pub waiting: u32,
}

struct Peer {
    desktop: RetainedProcess,
    writer: RetainedProcess,
    helper: RetainedProcess,
    pipe: Option<NamedPipeClient>,
    ticket: Ticket,
}

impl Peer {
    async fn connect(
        main: ProcessIdentity,
        target: &Target,
        package: &Package,
    ) -> Result<Option<Self>> {
        let mut pipe = match open_secure_byte_pipe_client(&wire::endpoint(&main)) {
            Ok(pipe) => pipe,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let desktop = retained(&main)?;
        let writer = target.writer(&main)?;
        let server = named_pipe_server_identity(&pipe)?;
        let helper = retained(&server)?;
        ensure!(same_file(&server.executable_path, &target.helper)?, "退出助手不是本安装的组件。");
        parent_of(&main, &server)?;
        let origin = snapshot_process(process::id())?;
        let expected = Ticket::new(target.digest.clone(), package, &origin, &main);
        let ticket: Ticket = wire::receive(&mut pipe).await?;
        ticket.check(&expected)?;
        Ok(Some(Self { desktop, writer, helper, pipe: Some(pipe), ticket }))
    }

    async fn ask(&mut self, phase: Step) -> Result<Reply> {
        let pipe = self.pipe.as_mut().context("窗口连接已关闭。")?;
        self.ticket.check(&self.ticket)?;
        ensure!(
            self.desktop.is_running()?
                && self.writer.is_running()?
                && self.helper.is_running()?
                && named_pipe_server_identity(pipe)? == *self.helper.identity(),
            "窗口进程身份已改变。"
        );
        wire::send(pipe, &self.ticket.step(phase)).await?;
        let reply: Reply = wire::receive(pipe).await?;
        ensure!(reply.id == self.ticket.id && reply.phase == phase, "安装程序收到无效的退出回执。");
        ensure!(reply.result == Vote::Ok, "{}", reply.result.reason());
        ensure!(reply.windows > 0 && reply.windows <= 1024, "无法确认受影响的窗口。");
        if phase == Step::Commit {
            self.pipe.take();
        }
        Ok(reply)
    }
}

pub(crate) struct Meeting {
    peers: Vec<Peer>,
    runtime: Runtime,
    pub target: Target,
    pub summary: Summary,
}

/// Chromium shares its executable with child processes. Every independent Main must answer;
/// only child processes whose ancestry is verified may have no listener of their own.
fn check_coverage(peers: &[Peer], mut missing: Vec<ProcessIdentity>) -> Result<()> {
    let mut parents: Vec<_> = peers.iter().map(|p| p.desktop.identity().process_id).collect();
    let mut seen = BTreeSet::new();
    while let Some(pid) = parents.pop() {
        if missing.is_empty() {
            break;
        }
        if !seen.insert(pid) {
            continue;
        }
        for child in child_process_identities(pid)? {
            if let Some(index) = missing.iter().position(|item| item == &child) {
                missing.swap_remove(index);
                parents.push(child.process_id);
            }
        }
    }
    ensure!(missing.is_empty(), "部分窗口不支持协调退出，请手动关闭后重试。");
    Ok(())
}

impl Meeting {
    pub(crate) fn probe(host: &dyn Host, plan: &Plan, release: &Release) -> Result<Self> {
        let target = Target::load(host, &plan.root, &release.descriptor.bundle_namespace)?;
        let package = Package::new(release, &target)?;
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let mut peers = Vec::new();
        let mut missing = Vec::new();
        for program in host.running_in(&plan.root)? {
            if !program.path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("Aura.exe")) {
                continue;
            }
            let process = snapshot_process(program.process_id)?;
            ensure!(same_file(&target.desktop, &process.executable_path)?, "另一个版本也在运行。");
            let result = runtime.block_on(async {
                timeout(Duration::from_secs(25), Peer::connect(process.clone(), &target, &package))
                    .await
            })??;
            if let Some(peer) = result {
                peers.push(peer);
            } else {
                missing.push(process);
            }
        }
        ensure!(!peers.is_empty(), "当前版本不支持协调退出。");
        check_coverage(&peers, missing)?;
        let mut meeting = Self { peers, runtime, target, summary: Summary::default() };
        meeting.summary = meeting.exchange(Step::Inspect, &AtomicBool::new(false))?;
        Ok(meeting)
    }

    fn exchange(&mut self, step: Step, cancelled: &AtomicBool) -> Result<Summary> {
        self.runtime.block_on(async {
            let mut summary = Summary::default();
            let result = async {
                for peer in &mut self.peers {
                    let reply = peer.ask(step).await?;
                    summary.windows = summary.windows.saturating_add(reply.windows);
                    summary.drafts = summary.drafts.saturating_add(reply.drafts);
                    summary.work = summary.work.saturating_add(reply.work);
                    summary.waiting = summary.waiting.saturating_add(reply.waiting);
                }
                Ok(summary)
            };
            tokio::select! {
                report = timeout(Duration::from_secs(120), result) => report.context("等待退出超时，请返回 Aura 后重试。")?,
                () = async {
                    while !cancelled.load(Ordering::Acquire) {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                } => bail!("已取消安装。"),
            }
        })
    }

    pub(crate) fn prepare(&mut self, host: &dyn Host, cancelled: &AtomicBool) -> Result<()> {
        self.target.recheck(host)?;
        self.exchange(Step::Intent, cancelled)?;
        ensure!(!cancelled.load(Ordering::Acquire), "已取消安装。");
        self.exchange(Step::Save, cancelled)?;
        self.target.recheck(host)?;
        Ok(())
    }

    pub(crate) fn confirm(&mut self, host: &dyn Host) -> Result<()> {
        self.target.recheck(host)?;
        self.exchange(Step::Commit, &AtomicBool::new(false))?;
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let mut released = true;
            for peer in &self.peers {
                released &= !peer.desktop.is_running()?
                    && !peer.helper.is_running()?
                    && !peer.writer.is_running()?;
            }
            let running = host.running_in(&self.target.root)?;
            if released && running.is_empty() {
                break;
            }
            if Instant::now() >= until {
                return Err(crate::install::FolderInUse {
                    folder: self.target.root.clone(),
                    programs: running,
                }
                .into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        self.target.recheck(host)
    }
}
