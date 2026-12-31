//! Vault file operations reuse the filesystem broker's WorkspacePath parser,
//! SecurePathResolver and handle-bound publication primitives. This narrower
//! root rejects junctions and hardlinks even if their target stays inside it.
mod read_batch;
pub use read_batch::VaultReadBatch;

use aura_domain_common::{Revision, WorkspaceId, WorkspacePath};
use aura_windows_platform::{
    HandleBoundPublishedFile, NativeFileIdentity, NativePathInfo, VerifiedFile, final_path_within,
    handle_bound_create_directory, handle_bound_create_new, handle_bound_delete,
    handle_bound_replace_checked, inspect_existing_path, open_held_for_move, open_held_for_read,
    open_verified_publish_parent,
};
use aura_workspace::SecurePathResolver;
use aura_workspace_domain::{CatalogFreshness, WorkspaceState, WorkspaceSummary};
use std::{
    ffi::OsStr,
    io::{self, Read},
    path::{Path, PathBuf},
};

const MAX_BYTES: u64 = 1_048_576;

#[derive(Debug, thiserror::Error)]
pub enum VaultFileError {
    #[error("Vault filesystem error: {0}")]
    Io(#[from] io::Error),
    #[error("unsafe Vault path or file identity")]
    UnsafePath,
    #[error("Vault contains more than {limit} user notes")]
    NoteLimit { limit: usize },
    #[error(
        "Vault traversal work limit reached; reduce the number of folders or unrelated files and retry"
    )]
    TraversalLimit,
    #[error("Vault file exceeds the size limit of {limit} bytes")]
    FileTooLarge { limit: u64 },
    #[error("Vault content conflict; current hash: {current_hash:?}")]
    Conflict { current_hash: Option<String> },
    #[error("Vault publication failed: {0}")]
    Publication(#[from] aura_windows_platform::HandlePublishError),
    #[error("Vault rollback failed; reconciliation required")]
    RecoveryRequired,
}

pub struct VaultFileSystem {
    root: PathBuf,
    file_limit: u64,
    anchor: NativePathInfo,
    tail: PathBuf,
    root_identity: std::sync::Mutex<Option<NativeFileIdentity>>,
}

pub struct VaultChange {
    pub path: WorkspacePath,
    pub expected_hash: Option<String>,
    pub bytes: Option<Vec<u8>>,
}
pub struct VaultRead {
    pub bytes: Vec<u8>,
    pub hash: String,
    pub identity: NativeFileIdentity,
    pub modified: Option<std::time::SystemTime>,
}
pub struct VaultEntry {
    pub path: WorkspacePath,
    pub directory: bool,
    stamp: Option<VaultFileStamp>,
}
#[derive(Clone, Copy)]
pub struct VaultFileStamp {
    pub size: u64,
    pub modified: std::time::SystemTime,
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum ScanMode {
    Markdown,
    All,
    CountMarkdown,
}

struct Parents {
    held: Vec<VerifiedFile>,
    leaf: String,
}
impl Parents {
    fn parent(&self) -> &VerifiedFile {
        self.held.last().expect("held root")
    }
}

impl VaultFileSystem {
    pub fn new(root: PathBuf) -> Result<Self, VaultFileError> {
        Self::with_file_limit(root, MAX_BYTES)
    }

    pub fn with_file_limit(root: PathBuf, file_limit: u64) -> Result<Self, VaultFileError> {
        if !root.is_absolute() || !(1..=64 * 1024 * 1024).contains(&file_limit) {
            return Err(VaultFileError::UnsafePath);
        }
        reject_ancestor_links(&root)?;
        let mut nearest = root.as_path();
        while !nearest.try_exists()? {
            nearest = nearest.parent().ok_or(VaultFileError::UnsafePath)?;
        }
        if inspect_existing_path(nearest, false)?.is_reparse_point {
            return Err(VaultFileError::UnsafePath);
        }
        let tail =
            root.strip_prefix(nearest).map_err(|_| VaultFileError::UnsafePath)?.to_path_buf();
        let anchor = open_verified_publish_parent(nearest)?;
        if anchor.info().is_reparse_point {
            return Err(VaultFileError::UnsafePath);
        }
        Ok(Self {
            root,
            file_limit,
            anchor: anchor.info().clone(),
            tail,
            root_identity: std::sync::Mutex::new(None),
        })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn exists(&self) -> Result<bool, VaultFileError> {
        Ok(self.root.try_exists()?)
    }
    pub fn identity(&self) -> Result<NativeFileIdentity, VaultFileError> {
        let parents = self.parents(&WorkspacePath::parse(".identity").expect("leaf"), false)?;
        Ok(parents.parent().info().identity.clone())
    }
    pub fn directory_identity(&self) -> Result<aura_domain_common::FileIdentity, VaultFileError> {
        Ok(wire_identity(&self.identity()?))
    }

    pub fn ensure_directories(&self, directories: &[&str]) -> Result<(), VaultFileError> {
        for directory in directories {
            let path = WorkspacePath::parse(format!("{directory}/.layout"))
                .map_err(|_| VaultFileError::UnsafePath)?;
            self.parents(&path, true)?;
        }
        Ok(())
    }
    fn resolver(&self, root: &VerifiedFile) -> Result<SecurePathResolver, VaultFileError> {
        let i = &root.info().identity;
        let summary = WorkspaceSummary {
            workspace_id: WorkspaceId::new(),
            display_name: "Vault".into(),
            selected_root: self.root.display().to_string(),
            canonical_root: root.info().final_path.display().to_string(),
            root_identity: Some(wire_identity(i)),
            state: WorkspaceState::Online,
            revision: Revision::INITIAL,
            catalog_freshness: CatalogFreshness::Unavailable,
            authorization_epoch: Revision::INITIAL,
        };
        SecurePathResolver::from_workspace(&summary).map_err(|_| VaultFileError::UnsafePath)
    }
    fn parents(&self, path: &WorkspacePath, create: bool) -> Result<Parents, VaultFileError> {
        reject_ancestor_links(&self.root)?;
        if path.is_root() {
            return Err(VaultFileError::UnsafePath);
        }
        let mut held = vec![];
        let mut current = open_verified_publish_parent(&self.anchor.final_path)?;
        if current.info().identity != self.anchor.identity {
            return Err(VaultFileError::UnsafePath);
        }
        for component in self.tail.components() {
            let name = component.as_os_str();
            let next = current.info().final_path.join(name);
            if !next.try_exists()? && create {
                let created = handle_bound_create_directory(&current, name)?;
                drop(created);
            }
            let info = inspect_existing_path(&next, false)?;
            if info.is_reparse_point
                || info.identity.volume_serial_number != self.anchor.identity.volume_serial_number
            {
                return Err(VaultFileError::UnsafePath);
            }
            let child = open_verified_publish_parent(&next)?;
            held.push(current);
            current = child;
        }
        let root_info = current.info().clone();
        let mut identity = self.root_identity.lock().unwrap_or_else(|e| e.into_inner());
        if identity.as_ref().is_some_and(|known| known != &root_info.identity) {
            return Err(VaultFileError::UnsafePath);
        }
        *identity = Some(root_info.identity.clone());
        drop(identity);
        let resolver = self.resolver(&current)?;
        held.push(current);
        let mut components = path.as_str().split('/').collect::<Vec<_>>();
        let leaf = components.pop().ok_or(VaultFileError::UnsafePath)?.to_owned();
        for component in components {
            let parent = held.last().expect("held root");
            let next = parent.info().final_path.join(component);
            if !next.try_exists()? && create {
                let created = handle_bound_create_directory(parent, OsStr::new(component))?;
                drop(created);
            }
            let info = inspect_existing_path(&next, false)?;
            if info.is_reparse_point
                || !final_path_within(&root_info, &info)
                || info.identity.volume_serial_number != root_info.identity.volume_serial_number
            {
                return Err(VaultFileError::UnsafePath);
            }
            held.push(open_verified_publish_parent(&next)?);
        }
        // The same final-path resolver as ordinary fs tools establishes the
        // destination parent. Holding every directory prevents later replacement.
        resolver.validate_parent(path).map_err(|_| VaultFileError::UnsafePath)?;
        Ok(Parents { held, leaf })
    }
    pub fn read(&self, path: &WorkspacePath) -> Result<VaultRead, VaultFileError> {
        self.read_inner(path, self.file_limit).map_err(size_as_unsafe)
    }

    pub fn read_bounded(
        &self,
        path: &WorkspacePath,
        limit: u64,
    ) -> Result<VaultRead, VaultFileError> {
        self.read_inner(path, limit.min(self.file_limit))
    }

    fn read_inner(&self, path: &WorkspacePath, limit: u64) -> Result<VaultRead, VaultFileError> {
        let parents = self.parents(path, false)?;
        read_leaf(parents.parent(), &parents.leaf, limit)
    }
    /// Prevalidate the whole batch, publish with held parents and exclusive
    /// hash checks, compensate earlier effects if a later publication fails.
    pub fn apply(&self, changes: &[VaultChange]) -> Result<(), VaultFileError> {
        let mut before = vec![];
        let mut seen = std::collections::BTreeSet::new();
        for change in changes {
            if !seen.insert(change.path.as_str().to_lowercase()) {
                return Err(VaultFileError::UnsafePath);
            }
            let previous = match self.read(&change.path) {
                Ok(r) => Some(r),
                Err(VaultFileError::Io(e)) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(e),
            };
            let actual = previous.as_ref().map(|r| r.hash.clone());
            if actual != change.expected_hash {
                return Err(VaultFileError::Conflict { current_hash: actual });
            }
            if change.bytes.as_ref().is_some_and(|b| b.len() as u64 > self.file_limit) {
                return Err(VaultFileError::FileTooLarge { limit: self.file_limit });
            }
            before.push(previous.map(|r| r.bytes));
        }
        for (done, change) in changes.iter().enumerate() {
            if let Err(error) = self.apply_one(change) {
                for (change, old) in changes[..done].iter().zip(&before[..done]).rev() {
                    let expected_hash =
                        change.bytes.as_ref().map(|b| blake3::hash(b).to_hex().to_string());
                    if self
                        .apply_one(&VaultChange {
                            path: change.path.clone(),
                            expected_hash,
                            bytes: old.clone(),
                        })
                        .is_err()
                    {
                        return Err(VaultFileError::RecoveryRequired);
                    }
                }
                return Err(error);
            }
        }
        Ok(())
    }
    fn apply_one(&self, change: &VaultChange) -> Result<(), VaultFileError> {
        let parents = self.parents(&change.path, true)?;
        let parent = parents.parent();
        let target = parent.info().final_path.join(&parents.leaf);
        if let Some(bytes) = &change.bytes {
            let publication: HandleBoundPublishedFile =
                if let Some(expected) = &change.expected_hash {
                    let read = self.read(&change.path)?;
                    handle_bound_replace_checked(
                        parent,
                        OsStr::new(&parents.leaf),
                        &read.identity,
                        expected,
                        bytes,
                    )?
                } else {
                    handle_bound_create_new(parent, OsStr::new(&parents.leaf), bytes)?
                };
            publication.commit()?;
        } else {
            let held = open_held_for_move(&target)?;
            let read = checked_read_bounded(&held, self.file_limit).map_err(size_as_unsafe)?;
            if Some(&read.hash) != change.expected_hash.as_ref() {
                return Err(VaultFileError::Conflict { current_hash: Some(read.hash) });
            }
            // Bind the exact object, denying in-place writes during the final
            // condition check and deletion. No path-based remove_file follows.
            handle_bound_delete(held.file())?;
        }
        Ok(())
    }
    pub fn list_markdown(&self, max_files: usize) -> Result<Vec<WorkspacePath>, VaultFileError> {
        Ok(self.scan(max_files, ScanMode::Markdown)?.into_iter().map(|entry| entry.path).collect())
    }
    pub fn list_markdown_stamps(
        &self,
        max_files: usize,
    ) -> Result<Vec<(WorkspacePath, Option<VaultFileStamp>)>, VaultFileError> {
        Ok(self
            .scan(max_files, ScanMode::Markdown)?
            .into_iter()
            .map(|entry| (entry.path, entry.stamp))
            .collect())
    }
    pub fn list_all(&self, max_files: usize) -> Result<Vec<VaultEntry>, VaultFileError> {
        self.scan(max_files, ScanMode::All)
    }
    pub fn check_markdown_capacity(&self, limit: usize) -> Result<(), VaultFileError> {
        self.scan(limit, ScanMode::CountMarkdown).map(|_| ())
    }
    fn scan(&self, max_files: usize, mode: ScanMode) -> Result<Vec<VaultEntry>, VaultFileError> {
        if !self.exists()? {
            return Ok(vec![]);
        }
        let held = self.parents(&WorkspacePath::parse(".scan").expect("leaf"), false)?;
        let root = held.parent().info().final_path.clone();
        let all = mode == ScanMode::All;
        let mut notes = 0usize;
        let mut pending = vec![(root, String::new())];
        let mut files = vec![];
        // Traversal has a separate work bound so directories and support files do not
        // consume note slots. Full-tree callers also budget entries they will export.
        let work_limit =
            if all { max_files } else { max_files.saturating_mul(16).saturating_add(256) };
        let mut visited = 0usize;
        while let Some((directory, prefix)) = pending.pop() {
            if inspect_existing_path(&directory, false)?.is_reparse_point {
                return Err(VaultFileError::UnsafePath);
            }
            let directory_held = open_verified_publish_parent(&directory)?;
            if !final_path_within(held.parent().info(), directory_held.info()) {
                return Err(VaultFileError::UnsafePath);
            }
            for entry in std::fs::read_dir(&directory_held.info().final_path)? {
                let entry = entry?;
                // Bound actual scan work, including empty directories and files
                // excluded from the Markdown index, rather than only matches.
                visited += 1;
                if visited > work_limit {
                    return Err(VaultFileError::TraversalLimit);
                }
                let filename = entry.file_name();
                let name = filename.to_string_lossy();
                if !all
                    && (name.starts_with('.')
                        || (prefix.is_empty() && name.eq_ignore_ascii_case("README.md")))
                {
                    continue;
                }
                let markdown =
                    Path::new(&*name).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
                if mode == ScanMode::CountMarkdown && !entry.file_type()?.is_dir() {
                    // Counting only needs the directory entry. Opening files, constructing paths,
                    // reading timestamps and sorting results belong to the index scan.
                    notes += usize::from(markdown);
                    if notes > max_files {
                        return Err(VaultFileError::NoteLimit { limit: max_files });
                    }
                    continue;
                }
                let rel = format!("{prefix}{name}");
                let path = WorkspacePath::parse(&rel).map_err(|_| VaultFileError::UnsafePath)?;
                let (reparse, directory, stamp) = if all {
                    let info = inspect_existing_path(&entry.path(), false)?;
                    (info.is_reparse_point, info.is_directory, None)
                } else {
                    // Directory enumeration supplies a stamp, including for files we never open.
                    // A stamp is only an index hint; content reads still bind verified handles.
                    let metadata = entry.metadata()?;
                    let reparse = is_reparse(&metadata);
                    let stamp = (!reparse && metadata.is_file())
                        .then(|| {
                            metadata
                                .modified()
                                .ok()
                                .map(|modified| VaultFileStamp { size: metadata.len(), modified })
                        })
                        .flatten();
                    (reparse, metadata.is_dir(), stamp)
                };
                if reparse && all {
                    return Err(VaultFileError::UnsafePath);
                }
                if !reparse && directory {
                    if all {
                        files.push(VaultEntry { path, directory: true, stamp: None });
                    }
                    pending.push((entry.path(), format!("{rel}/")));
                } else if all || markdown {
                    notes += 1;
                    if notes > max_files {
                        return Err(VaultFileError::NoteLimit { limit: max_files });
                    }
                    if mode != ScanMode::CountMarkdown {
                        files.push(VaultEntry { path, directory: false, stamp });
                    }
                }
            }
        }
        files.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
        Ok(files)
    }
}

#[cfg(windows)]
fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn wire_identity(identity: &NativeFileIdentity) -> aura_domain_common::FileIdentity {
    aura_domain_common::FileIdentity {
        volume_serial_number: identity.volume_serial_number.to_string(),
        file_id: identity.file_id.iter().map(|b| format!("{b:02x}")).collect(),
    }
}

fn reject_ancestor_links(root: &Path) -> Result<(), VaultFileError> {
    for path in root.ancestors() {
        match inspect_existing_path(path, false) {
            Ok(info) if info.is_reparse_point => return Err(VaultFileError::UnsafePath),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn read_leaf(parent: &VerifiedFile, leaf: &str, limit: u64) -> Result<VaultRead, VaultFileError> {
    let absolute = parent.info().final_path.join(leaf);
    let info = inspect_existing_path(&absolute, false)?;
    if info.is_reparse_point
        || info.is_directory
        || info.number_of_links != 1
        || !final_path_within(parent.info(), &info)
    {
        return Err(VaultFileError::UnsafePath);
    }
    let held = open_held_for_read(&absolute)?;
    if held.info().identity != info.identity || !final_path_within(parent.info(), held.info()) {
        return Err(VaultFileError::UnsafePath);
    }
    checked_read_bounded(&held, limit)
}

fn size_as_unsafe(error: VaultFileError) -> VaultFileError {
    match error {
        VaultFileError::FileTooLarge { .. } => VaultFileError::UnsafePath,
        error => error,
    }
}

fn checked_read_bounded(held: &VerifiedFile, limit: u64) -> Result<VaultRead, VaultFileError> {
    let metadata = held.file().metadata()?;
    if held.info().is_reparse_point || held.info().is_directory || held.info().number_of_links != 1
    {
        return Err(VaultFileError::UnsafePath);
    }
    if metadata.len() > limit {
        return Err(VaultFileError::FileTooLarge { limit });
    }
    // Avoid a sequence of tiny reads on newly created notes. Keep the size guard on
    // the actual stream and bound the reservation independently of the reported length.
    let mut bytes = Vec::with_capacity(metadata.len().min(64 * 1024) as usize + 1);
    held.file().take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(VaultFileError::FileTooLarge { limit });
    }
    Ok(VaultRead {
        hash: blake3::hash(&bytes).to_hex().to_string(),
        bytes,
        identity: held.info().identity.clone(),
        modified: metadata.modified().ok(),
    })
}
