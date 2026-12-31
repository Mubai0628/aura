use super::*;
use aura_domain_common::{ContentHash, WorkspacePath};

// Read the repository, branch and the exact stage slots of one literal file.
// Status is intentionally scoped: no untracked tree traversal and no optional index write.
impl GitReader {
    pub fn checkpoint(&self, path: &WorkspacePath) -> Result<GitFileCheckpoint> {
        let file = path.as_str();
        let raw = self.command(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "-z",
            "--no-renames",
            "--untracked-files=no",
            "--ignore-submodules=dirty",
            "--",
            file,
        ])?;
        let entries = self.command(&["ls-files", "--stage", "-z", "--", file])?;
        let fields = raw.split(|v| *v == 0).collect::<Vec<_>>();
        let field = |key: &[u8]| -> Result<String> {
            let part = fields
                .iter()
                .find_map(|p| p.strip_prefix(key))
                .ok_or_else(|| anyhow::anyhow!("git.checkpoint_head_unavailable: 未能确认仓库当前分支或提交。请检查仓库状态后重试。"))?;
            Ok(std::str::from_utf8(part)?.to_owned())
        };
        let head = field(b"# branch.oid ")?;
        let branch = field(b"# branch.head ")?;
        ensure!(
            !fields.iter().any(|p| p.starts_with(b"u ")),
            "git.checkpoint_conflict: 这个文件尚有冲突。请解决冲突后重试。"
        );
        ensure!(
            !["MERGE_HEAD", "rebase-apply", "rebase-merge", "CHERRY_PICK_HEAD", "REVERT_HEAD"]
                .iter()
                .any(|p| self.git_dir.join(p).exists()),
            "git.checkpoint_merge: 仓库正在合并、变基或撤销提交。请完成当前操作后重试。"
        );
        if !entries.is_empty() {
            let mut fields = entries.split(|v| *v == 0).filter(|v| !v.is_empty());
            let entry = fields.next().ok_or_else(|| {
                anyhow::anyhow!(
                    "git.checkpoint_index: 暂存区记录不完整。请检查这个文件的暂存状态后重试。"
                )
            })?;
            ensure!(
                fields.next().is_none()
                    && (entry.starts_with(b"100644 ") || entry.starts_with(b"100755 "))
                    && entry.splitn(2, |c| *c == b'\t').nth(1) == Some(file.as_bytes()),
                "git.checkpoint_unsupported_entry: 此路径没有唯一的普通文件记录。请核对文件类型和暂存路径后重试。"
            );
        }
        let id = |path: &Path| -> Result<String> {
            let i = aura_windows_platform::inspect_existing_path(path, false)?.identity;
            Ok(format!("{}:{:?}", i.volume_serial_number, i.file_id))
        };
        Ok(GitFileCheckpoint {
            repository: id(&self.common_dir)?,
            worktree: id(&self.git_dir)?,
            head,
            branch,
            index: ContentHash::blake3(&entries),
            modified: fields.iter().any(|p| p.starts_with(b"1 ")),
            tracked: !entries.is_empty(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GitFileCheckpoint {
    pub repository: String,
    pub worktree: String,
    pub head: String,
    pub branch: String,
    pub index: ContentHash,
    pub modified: bool,
    pub tracked: bool,
}

impl GitFileCheckpoint {
    pub fn same_base(&self, other: &Self) -> bool {
        self.repository == other.repository
            && self.worktree == other.worktree
            && self.head == other.head
            && self.branch == other.branch
            && self.index == other.index
    }
}
