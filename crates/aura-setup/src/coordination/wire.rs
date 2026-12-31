use anyhow::{Result, ensure};
use aura_domain_common::ReleaseBundleId;
use aura_windows_platform::ProcessIdentity;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const MAX_BYTES: u32 = 2048;
const LIFE: u64 = 120;
pub(super) const STEPS: [Step; 4] = [Step::Inspect, Step::Intent, Step::Save, Step::Commit];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Step {
    Inspect,
    Intent,
    Save,
    Commit,
    Abort,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Repair,
    Install,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Ticket {
    schema: u8,
    pub id: String,
    expires: u64,
    target: String,
    package: String,
    origin: (u32, u64),
    desktop: (u32, u64),
    pub action: Action,
    pub version: String,
}

fn generation(process: &ProcessIdentity) -> (u32, u64) {
    (process.process_id, process.creation_time_100ns)
}

pub(super) fn endpoint(main: &ProcessIdentity) -> String {
    format!(r"\\.\pipe\Aura.Install.v1.{}.{}", main.process_id, main.creation_time_100ns)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

impl Ticket {
    pub(super) fn new(
        target: String,
        installer: &super::identity::Package,
        origin: &ProcessIdentity,
        main: &ProcessIdentity,
    ) -> Self {
        let nonce = format!("{}{}", ReleaseBundleId::new(), ReleaseBundleId::new());
        Self {
            schema: 1,
            id: format!("{:x}", Sha256::digest(nonce.as_bytes()))[..32].to_owned(),
            expires: now() + LIFE,
            target,
            package: installer.digest.clone(),
            origin: generation(origin),
            desktop: generation(main),
            action: installer.action,
            version: installer.version.clone(),
        }
    }

    pub(super) fn check(&self, expected: &Self) -> Result<()> {
        let current = now();
        ensure!(
            self.expires > current
                && self.expires <= current + LIFE
                && self.id.len() == 32
                && self.id.bytes().all(|b| b.is_ascii_hexdigit()),
            "退出请求已过期，请重新确认。"
        );
        let mut own = expected.clone();
        own.id.clone_from(&self.id);
        own.expires = self.expires;
        ensure!(*self == own, "安装位置、更新包或运行中的实例已改变。");
        Ok(())
    }

    pub(super) fn step(&self, phase: Step) -> Question {
        Question { id: self.id.clone(), phase, action: self.action, version: self.version.clone() }
    }
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Question {
    pub id: String,
    pub phase: Step,
    pub action: Action,
    pub version: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Vote {
    Ok,
    Cancelled,
    Recording,
    Editor,
    Drafts,
    Busy,
    Failed,
    Browser,
    Window,
    Core,
    Changed,
    Process,
}

impl Vote {
    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::Ok => "",
            Self::Cancelled => "已取消退出。仍在运行的窗口可以继续使用。",
            Self::Recording => "录音还没有结束。请在 Aura 中停止并保留转写，或取消录音后重试。",
            Self::Editor => "还有未处理的编辑。请回到 Aura 保存或舍弃更改后重试。",
            Self::Drafts => "草稿、附件或窗口布局未能保存。请检查磁盘空间并等待写入完成后重试。",
            Self::Busy => "有任务或文件写入尚未完成。请等待，或在 Aura 中停止后重试。",
            Self::Browser => "网页拒绝关闭或浏览器数据保存失败。请先处理网页，再重试。",
            Self::Window => "窗口状态没有保存。请检查磁盘空间后重试。",
            Self::Core => "无法确认后台服务已正常保存并退出。请检查 Aura 状态后重试。",
            Self::Changed => "窗口或运行中的实例已改变。请核对后重新确认。",
            Self::Process => "后台程序或终端仍在运行。请先在 Aura 中处理后重试。",
            Self::Failed => "无法确认所有窗口已准备好。请回到 Aura 检查后重试。",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reply {
    pub id: String,
    pub phase: Step,
    pub result: Vote,
    pub windows: u32,
    pub drafts: u32,
    pub work: u32,
    pub waiting: u32,
}

pub(super) async fn send(
    stream: &mut (impl AsyncWrite + Unpin),
    value: &impl Serialize,
) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    let length = u32::try_from(bytes.len())?;
    ensure!(length <= MAX_BYTES, "退出请求过大。");
    stream.write_u32(length).await?;
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}

pub(super) async fn receive<T: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
) -> Result<T> {
    let length = stream.read_u32().await?;
    ensure!((1..=MAX_BYTES).contains(&length), "退出回执长度无效。");
    let mut bytes = vec![0; length as usize];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[cfg(test)]
mod installer_exit {
    use super::*;
    use crate::coordination::identity::Package;

    #[test]
    fn binds_installation_release_process_generation_expiry_and_allowed_fields() {
        let origin = aura_windows_platform::snapshot_process(std::process::id()).expect("self");
        let package =
            Package { action: Action::Repair, version: "0.4.3".into(), digest: "a".repeat(64) };
        let ticket = Ticket::new("root-data-identity".into(), &package, &origin, &origin);
        let mut other = ticket.clone();
        other.desktop.1 += 1;
        assert!(other.check(&ticket).is_err());
        let mut other = ticket.clone();
        other.origin.1 += 1;
        assert!(other.check(&ticket).is_err());
        let mut other = ticket.clone();
        other.target = "another-root".into();
        assert!(other.check(&ticket).is_err());
        let mut other = ticket.clone();
        other.expires = now();
        assert!(other.check(&ticket).is_err());
        let mut other = ticket.clone();
        other.action = Action::Install;
        assert!(other.check(&ticket).is_err());
        let mut other = ticket.clone();
        other.package = "b".repeat(64);
        assert!(other.check(&ticket).is_err());
        let mut extra = serde_json::to_value(ticket.step(Step::Intent)).expect("request");
        extra["path"] = serde_json::json!("must not be accepted");
        assert!(serde_json::from_value::<Question>(extra).is_err());
    }

    #[tokio::test]
    async fn the_logon_pipe_is_single_owner_and_refuses_an_unbounded_frame() {
        use aura_windows_platform::{
            create_secure_byte_pipe_server, named_pipe_client_identity, named_pipe_server_identity,
            open_secure_byte_pipe_client, snapshot_process,
        };
        let own = snapshot_process(std::process::id()).expect("self");
        let pipe = format!("{}.{}", endpoint(&own), ReleaseBundleId::new());
        let mut server = create_secure_byte_pipe_server(&pipe, true).expect("server");
        assert!(create_secure_byte_pipe_server(&pipe, true).is_err());
        let mut client = open_secure_byte_pipe_client(&pipe).expect("client");
        server.connect().await.expect("connected");
        assert_eq!(named_pipe_server_identity(&client).expect("server id"), own);
        assert_eq!(named_pipe_client_identity(&server).expect("client id"), own);
        assert!(crate::coordination::identity::retained(&own).is_ok());
        send(&mut client, &Step::Inspect).await.expect("write");
        assert_eq!(receive::<Step>(&mut server).await.expect("read"), Step::Inspect);
        client.write_u32(u32::MAX).await.expect("oversized length");
        assert!(receive::<Question>(&mut server).await.is_err());
    }
}
