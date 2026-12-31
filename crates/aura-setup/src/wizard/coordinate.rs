use super::pages;
use crate::{
    coordination::{self, Meeting},
    host::Host,
    install::{Plan, Release},
    payload::Archive,
};
use anyhow::Result;
use aura_pixel_window::{Action, PixelWindow};
use std::sync::atomic::{AtomicBool, Ordering};

/// Return to the instance on any refusal. Dropping the meeting closes the authenticated pipes,
/// including those windows that voted before another window refused.
pub(super) enum Decision {
    Later,
    Closed,
    Approved(Box<Meeting>),
}

fn prepare(
    window: &mut PixelWindow,
    meeting: &mut Meeting,
    host: &(dyn Host + Sync),
    plan: &Plan,
    release: &Release,
) -> Result<bool> {
    let cancelled = AtomicBool::new(false);
    let page = pages::waiting(
        &plan.kind,
        &release.version,
        "请在 Aura 窗口中确认退出，并处理未保存的更改。取消后可以继续使用 Aura。",
        true,
    );
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| meeting.prepare(host, &cancelled));
        window.run_until(
            &page,
            || worker.is_finished(),
            |_| {},
            |action| {
                if action == Action::Button("cancel") {
                    cancelled.store(true, Ordering::Release);
                }
            },
        );
        if !worker.is_finished() {
            cancelled.store(true, Ordering::Release);
        }
        let result = worker.join().map_err(|_| anyhow::anyhow!("等待窗口退出失败。"))?;
        if cancelled.load(Ordering::Acquire) { Ok(false) } else { result.map(|()| true) }
    })
}

pub(super) fn negotiate(
    window: &mut PixelWindow,
    host: &(dyn Host + Sync),
    plan: &Plan,
    release: &Release,
    archive: &mut Archive,
) -> Result<Decision> {
    let (kind, version) = (&plan.kind, &release.version);
    let mut retry: Option<String> = None;
    loop {
        if let Some(detail) = retry.take() {
            let mut page = pages::blocked(kind, version, &detail);
            if window.show(&mut page)? != Action::Button("retry") {
                return Ok(Decision::Later);
            }
        }
        if host.running_in(&plan.root)?.is_empty() {
            return Ok(Decision::Closed);
        }
        let checking =
            pages::waiting(kind, version, "正在检查安装包、磁盘空间和运行中的窗口。", false);
        let mut meeting =
            match window.run_work(&checking, |_| {}, || Meeting::probe(host, plan, release)) {
                Ok(meeting) => meeting,
                Err(_) => {
                    let mut page = pages::running(pages::running_frame(kind, version));
                    if window.show(&mut page)? != Action::Button("retry") {
                        return Ok(Decision::Later);
                    }
                    continue;
                }
            };
        window.run_work(
            &checking,
            |_| {},
            || coordination::preflight(archive, release, plan, &meeting.target),
        )?;
        let mut page = pages::offer(
            kind,
            version,
            &plan.root,
            &crate::host::folder_name(&release.descriptor.bundle_namespace),
            &meeting.summary,
        );
        if window.show(&mut page)? != Action::Button("exit") {
            return Ok(Decision::Later);
        }
        match prepare(window, &mut meeting, host, plan, release) {
            Ok(false) => return Ok(Decision::Later),
            Ok(true) => {}
            Err(error) => {
                retry = Some(format!("{error:#}"));
                continue;
            }
        }
        let confirming = pages::waiting(
            kind,
            version,
            "正在等待 Aura 和后台程序退出。文件释放后才会开始安装。",
            false,
        );
        let result = window.run_work(
            &confirming,
            |_| {},
            || {
                meeting.confirm(host)?;
                coordination::released(host, plan, release, &meeting.target)
            },
        );
        match result {
            Ok(()) => return Ok(Decision::Approved(Box::new(meeting))),
            Err(error) => retry = Some(format!("{error:#}")),
        }
    }
}
