use crate::{
    MAX_NOTE_BYTES, MemoryError, MemoryImportKind, MemoryImportMode, MemoryResult,
    index::MAX_USER_NOTES,
};
use aura_windows_platform::{
    DriveKind, NativeFileAccess, VerifiedFile, drive_kind, final_path_within, hold_directory_chain,
    open_verified_import_source, volume_root_of, windows_ordinal_compare_ignore_case,
};
use std::{
    cmp::Ordering,
    ffi::OsStr,
    fs,
    io::Read,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
};

pub(super) const MAX_BYTES: usize = 64 * MAX_NOTE_BYTES;
const MAX_PATH_BYTES: usize = MAX_NOTE_BYTES;
const MAX_TREE_ENTRIES: usize = 4 * MAX_USER_NOTES;
const HIDDEN: u32 = 0x2;
const REPARSE_POINT: u32 = 0x400;

pub(super) struct Sources {
    global_root: PathBuf,
}

pub(super) struct SourceFile {
    pub(super) path: PathBuf,
    pub(super) issue: Option<SourceIssue>,
}

pub(super) enum SourceIssue {
    Location,
    MultipleLinks,
    Unreadable,
}

impl SourceIssue {
    pub(super) fn message(&self) -> &'static str {
        match self {
            Self::Location => "无法核对文件位置。请选择本地且不在 Vault 内的原文件。",
            Self::MultipleLinks => "文件有多个硬链接。请复制为独立文件后重新预览。",
            Self::Unreadable => "无法读取文件。请解除占用或检查读取权限后重新预览。",
        }
    }
}

pub(super) enum Contents {
    Bytes(Vec<u8>),
    TooLarge,
}

impl Sources {
    pub(super) fn new(global_root: &Path) -> MemoryResult<Self> {
        Ok(Self { global_root: crate::roots::normalize_root(global_root)? })
    }

    fn in_vault(&self, path: &Path) -> bool {
        path.components().any(|part| eq(part.as_os_str(), OsStr::new(".memories")))
            || path
                .ancestors()
                .any(|ancestor| eq(ancestor.as_os_str(), self.global_root.as_os_str()))
    }

    fn check_selection(&self, path: &Path) -> MemoryResult<()> {
        if self.in_vault(path)
            || !matches!(
                path.components().next(),
                Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
            )
        {
            return Err(MemoryError::ImportLocation);
        }
        let volume = volume_root_of(path).ok_or(MemoryError::ImportLocation)?;
        if !matches!(
            drive_kind(&volume)?,
            DriveKind::Fixed | DriveKind::Removable | DriveKind::Optical | DriveKind::RamDisk
        ) {
            return Err(MemoryError::ImportLocation);
        }
        Ok(())
    }

    fn directories(&self, path: &Path) -> MemoryResult<Vec<VerifiedFile>> {
        self.check_selection(path)?;
        let directories = hold_directory_chain(path, false)
            .map_err(|_| MemoryError::ImportLocation)?
            .ok_or(MemoryError::ImportLocation)?;
        let dir = directories.last().ok_or(MemoryError::ImportLocation)?;
        if self.in_vault(&dir.info().final_path) {
            return Err(MemoryError::ImportLocation);
        }
        Ok(directories)
    }

    pub(super) fn enumerate(
        &self,
        kind: MemoryImportKind,
        mode: MemoryImportMode,
        paths: &[String],
    ) -> MemoryResult<Vec<SourceFile>> {
        if paths.is_empty()
            || paths.len() > MAX_USER_NOTES
            || paths.iter().map(String::len).sum::<usize>() > MAX_PATH_BYTES
        {
            return Err(MemoryError::ImportLimit);
        }
        let mut files = Vec::new();
        let mut bytes = 0usize;
        let mut path_bytes = 0usize;
        let mut add = |path: PathBuf, size: u64, issue: Option<SourceIssue>| {
            bytes = bytes.saturating_add(size.min(MAX_NOTE_BYTES as u64 + 1) as usize);
            path_bytes = path_bytes.saturating_add(path.to_string_lossy().len());
            if files.len() >= MAX_USER_NOTES || bytes > MAX_BYTES || path_bytes > MAX_PATH_BYTES {
                return Err(MemoryError::ImportLimit);
            }
            files.push(SourceFile { path, issue });
            Ok(())
        };
        match kind {
            MemoryImportKind::Files => {
                for path in paths {
                    let (file, _parents) = self
                        .open(Path::new(path), mode)
                        .map_err(|_| MemoryError::ImportLocation)?;
                    add(file.info().final_path.clone(), file.file().metadata()?.len(), None)?;
                }
            }
            MemoryImportKind::Folder => {
                let [dir] = paths else {
                    return Err(MemoryError::ImportLocation);
                };
                let mut pending = vec![PathBuf::from(dir)];
                let mut visited = 0usize;
                while let Some(dir) = pending.pop() {
                    let held = self.directories(&dir)?;
                    let parent = held.last().expect("held directory");
                    for entry in fs::read_dir(&parent.info().final_path)? {
                        visited += 1;
                        if visited > MAX_TREE_ENTRIES {
                            return Err(MemoryError::ImportLimit);
                        }
                        let entry = entry?;
                        let path = entry.path();
                        let meta = entry.metadata()?;
                        if meta.file_attributes() & (HIDDEN | REPARSE_POINT) != 0
                            || entry.file_name().to_string_lossy().starts_with('.')
                            || self.in_vault(&path)
                        {
                            continue;
                        }
                        if meta.is_dir() {
                            pending.push(path);
                        } else if meta.is_file() && supported(&path, mode) {
                            match self.open(&path, mode) {
                                Ok((file, _parents)) => match file.file().metadata() {
                                    Ok(stats) => {
                                        add(file.info().final_path.clone(), stats.len(), None)?
                                    }
                                    Err(_) => add(path, meta.len(), Some(SourceIssue::Unreadable))?,
                                },
                                Err(issue) => add(path, meta.len(), Some(issue))?,
                            }
                        }
                    }
                }
            }
        }
        files.sort_unstable_by(|a, b| {
            windows_ordinal_compare_ignore_case(a.path.as_os_str(), b.path.as_os_str())
                .unwrap_or_else(|_| a.path.cmp(&b.path))
        });
        files.dedup_by(|a, b| eq(a.path.as_os_str(), b.path.as_os_str()));
        Ok(files)
    }

    pub(super) fn open(
        &self,
        path: &Path,
        mode: MemoryImportMode,
    ) -> Result<(VerifiedFile, Vec<VerifiedFile>), SourceIssue> {
        if !supported(path, mode) || self.in_vault(path) {
            return Err(SourceIssue::Location);
        }
        let name = path
            .file_name()
            .and_then(OsStr::to_str)
            .filter(|n| !n.contains(':') && !n.ends_with(['.', ' ']))
            .ok_or(SourceIssue::Location)?;
        let held = self
            .directories(path.parent().ok_or(SourceIssue::Location)?)
            .map_err(|_| SourceIssue::Location)?;
        let parent = held.last().expect("held import parent");
        let absolute = parent.info().final_path.join(name);
        let file = open_verified_import_source(&absolute, NativeFileAccess::Read)
            .map_err(|_| SourceIssue::Unreadable)?;
        if file.info().is_directory
            || !final_path_within(parent.info(), file.info())
            || self.in_vault(&file.info().final_path)
        {
            return Err(SourceIssue::Location);
        }
        if file.info().number_of_links != 1 {
            return Err(SourceIssue::MultipleLinks);
        }
        Ok((file, held))
    }

    pub(super) fn read(
        &self,
        path: &Path,
        mode: MemoryImportMode,
    ) -> Result<Contents, SourceIssue> {
        let (file, _held) = self.open(path, mode)?;
        let len = file.file().metadata().map_err(|_| SourceIssue::Unreadable)?.len();
        if len > MAX_NOTE_BYTES as u64 {
            return Ok(Contents::TooLarge);
        }
        let mut bytes = Vec::with_capacity(len as usize);
        file.file()
            .take(MAX_NOTE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| SourceIssue::Unreadable)?;
        if bytes.len() > MAX_NOTE_BYTES {
            return Ok(Contents::TooLarge);
        }
        Ok(Contents::Bytes(bytes))
    }
}

fn eq(a: &OsStr, b: &OsStr) -> bool {
    windows_ordinal_compare_ignore_case(a, b).is_ok_and(|order| order == Ordering::Equal)
}

fn supported(path: &Path, mode: MemoryImportMode) -> bool {
    let accepted: &[&str] = match mode {
        MemoryImportMode::AuraNative => &["txt", "md", "markdown"],
        MemoryImportMode::OtherAgent => &["txt", "md", "markdown", "json", "jsonl", "yaml", "yml"],
    };
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| accepted.iter().any(|allowed| ext.eq_ignore_ascii_case(allowed)))
}
