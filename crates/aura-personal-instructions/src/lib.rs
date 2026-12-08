#![forbid(unsafe_code)]

mod contract;
pub use contract::*;

use aura_domain_common::{ContentHash, ContentHashAlgorithm, WorkspacePath, display_path};
use aura_fs_tools::vault::{VaultChange, VaultFileError, VaultFileSystem, VaultRead};
use aura_windows_platform::{HandlePublishError, PublishLocation};
use aura_workspace::{
    AGENTS_DOCUMENT_MAX_BYTES, AgentsInstructionDocument, decode_agents_document,
};
use std::{io, path::Path, sync::Mutex};

const CURRENT: &str = "AGENTS.md";
const PREVIOUS: &str = ".aura-personal-instructions.previous.md";
// Only the desktop mutations need to serialize with each other. The file CAS covers editors.
static WRITE: Mutex<()> = Mutex::new(());

#[derive(Debug, thiserror::Error)]
pub enum PersonalInstructionsError {
    #[error("personal instructions changed")]
    Conflict,
    #[error("there is no earlier saved version")]
    NoPrevious,
    #[error("personal instructions exceed {AGENTS_DOCUMENT_MAX_BYTES} bytes")]
    TooLarge,
    #[error("personal instructions contain a possible {0}")]
    Secret(String),
    #[error("personal instructions are unreadable: {0}")]
    Unreadable(String),
    #[error(transparent)]
    File(#[from] VaultFileError),
}

impl PersonalInstructionsError {
    pub fn issue(&self) -> PersonalInstructionsIssue {
        match self {
            Self::TooLarge | Self::File(VaultFileError::FileTooLarge { .. }) => {
                PersonalInstructionsIssue::TooLarge { limit_bytes: AGENTS_DOCUMENT_MAX_BYTES }
            }
            Self::Secret(kind) => {
                PersonalInstructionsIssue::Secret { credential_kind: kind.clone() }
            }
            error => PersonalInstructionsIssue::Unreadable { reason: error.to_string() },
        }
    }

    pub fn write_may_have_committed(&self) -> bool {
        matches!(self, Self::File(VaultFileError::RecoveryRequired))
            || matches!(self, Self::File(VaultFileError::Publication(error))
                if error.location() == PublishLocation::Unconfirmable)
    }
}

pub fn load(
    data_root: &Path,
) -> Result<Option<AgentsInstructionDocument>, PersonalInstructionsError> {
    let fs = VaultFileSystem::new(data_root.to_path_buf())?;
    let path = path(CURRENT);
    let Some(read) = optional(fs.read_bounded(&path, AGENTS_DOCUMENT_MAX_BYTES))? else {
        return Ok(None);
    };
    let document = checked_document(&path, &read.bytes)?;
    Ok((!document.normalized_content.trim().is_empty()).then_some(document))
}

pub fn view(data_root: &Path) -> PersonalInstructionsView {
    match VaultFileSystem::new(data_root.to_path_buf()) {
        Ok(fs) => snapshot(&fs),
        Err(error) => blocked(data_root, error.into()),
    }
}

pub fn save(
    data_root: &Path,
    input: PersonalInstructionsSave,
) -> Result<PersonalInstructionsView, PersonalInstructionsError> {
    let _guard = WRITE.lock().unwrap_or_else(|error| error.into_inner());
    let fs = VaultFileSystem::new(data_root.to_path_buf())?;
    let active = path(CURRENT);
    let current = optional(fs.read_bounded(&active, u64::MAX))?;
    compare(current.as_ref(), input.expected_hash.as_ref())?;
    let candidate = input.content.into_bytes();
    checked_document(&active, &candidate)?;
    if current.as_ref().is_some_and(|old| old.bytes == candidate) {
        return Ok(snapshot(&fs));
    }

    let mut changes = Vec::with_capacity(2);
    // Keep recovery material only from readable, credential-free content.
    if let Some(old) = current
        && checked_document(&active, &old.bytes).is_ok()
    {
        let previous = path(PREVIOUS);
        let prior = optional(fs.read_bounded(&previous, u64::MAX))?;
        changes.push(VaultChange {
            path: previous,
            expected_hash: prior.map(|read| read.hash),
            bytes: Some(old.bytes),
        });
    }
    changes.push(VaultChange {
        path: active,
        expected_hash: input.expected_hash.map(|hash| hash.hex),
        bytes: Some(candidate),
    });
    publish(&fs, &changes)?;
    Ok(snapshot(&fs))
}

pub fn restore(
    data_root: &Path,
    input: PersonalInstructionsRestore,
) -> Result<PersonalInstructionsView, PersonalInstructionsError> {
    let _guard = WRITE.lock().unwrap_or_else(|error| error.into_inner());
    let fs = VaultFileSystem::new(data_root.to_path_buf())?;
    let active = path(CURRENT);
    let current = optional(fs.read_bounded(&active, u64::MAX))?;
    compare(current.as_ref(), input.expected_hash.as_ref())?;
    let backup = optional(fs.read_bounded(&path(PREVIOUS), AGENTS_DOCUMENT_MAX_BYTES))?
        .ok_or(PersonalInstructionsError::NoPrevious)?;
    compare(Some(&backup), Some(&input.previous_hash))?;
    checked_document(&active, &backup.bytes)?;
    if !current.as_ref().is_some_and(|old| old.hash == backup.hash) {
        publish(
            &fs,
            &[VaultChange {
                path: active,
                expected_hash: input.expected_hash.map(|hash| hash.hex),
                bytes: Some(backup.bytes),
            }],
        )?;
    }
    Ok(snapshot(&fs))
}

fn snapshot(fs: &VaultFileSystem) -> PersonalInstructionsView {
    let active = path(CURRENT);
    let read = match optional(fs.read_bounded(&active, u64::MAX)) {
        Ok(read) => read,
        Err(error) => return blocked(fs.root(), error),
    };
    let hash = read.as_ref().map(version);
    let previous_hash = optional(fs.read_bounded(&path(PREVIOUS), AGENTS_DOCUMENT_MAX_BYTES))
        .ok()
        .flatten()
        .filter(|backup| checked_document(&active, &backup.bytes).is_ok())
        .map(|backup| version(&backup))
        .filter(|backup| Some(backup) != hash.as_ref());
    let (content, issue) = match read.map(|read| checked_document(&active, &read.bytes)) {
        Some(Ok(document)) => (Some(document.normalized_content), None),
        Some(Err(error)) => (None, Some(error.issue())),
        None => (None, None),
    };
    PersonalInstructionsView {
        directory: display_path(fs.root()),
        directory_identity: fs.directory_identity().ok(),
        content,
        hash,
        previous_hash,
        issue,
        can_edit: true,
    }
}

fn blocked(root: &Path, error: PersonalInstructionsError) -> PersonalInstructionsView {
    PersonalInstructionsView {
        directory: display_path(root),
        directory_identity: VaultFileSystem::new(root.to_owned())
            .and_then(|fs| fs.directory_identity())
            .ok(),
        content: None,
        hash: None,
        previous_hash: None,
        issue: Some(error.issue()),
        can_edit: false,
    }
}

fn path(name: &str) -> WorkspacePath {
    WorkspacePath::parse(name).expect("fixed personal instructions path")
}

fn optional(
    result: Result<VaultRead, VaultFileError>,
) -> Result<Option<VaultRead>, PersonalInstructionsError> {
    match result {
        Ok(read) => Ok(Some(read)),
        Err(VaultFileError::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn version(read: &VaultRead) -> ContentHash {
    ContentHash::new(ContentHashAlgorithm::Blake3, &read.hash).expect("verified file hash")
}

fn compare(
    read: Option<&VaultRead>,
    expected: Option<&ContentHash>,
) -> Result<(), PersonalInstructionsError> {
    if read.map(version).as_ref() == expected {
        Ok(())
    } else {
        Err(PersonalInstructionsError::Conflict)
    }
}

fn checked_document(
    path: &WorkspacePath,
    bytes: &[u8],
) -> Result<AgentsInstructionDocument, PersonalInstructionsError> {
    if bytes.len() as u64 > AGENTS_DOCUMENT_MAX_BYTES {
        return Err(PersonalInstructionsError::TooLarge);
    }
    let document = decode_agents_document(path, bytes)
        .map_err(|error| PersonalInstructionsError::Unreadable(error.to_string()))?;
    if let Some(kind) = aura_secret_scanner::detect_text(&document.normalized_content) {
        return Err(PersonalInstructionsError::Secret(kind.into()));
    }
    Ok(document)
}

fn publish(fs: &VaultFileSystem, changes: &[VaultChange]) -> Result<(), PersonalInstructionsError> {
    fs.apply(changes).map_err(|error| match error {
        VaultFileError::Conflict { .. }
        | VaultFileError::Publication(
            HandlePublishError::TargetContentChanged { .. }
            | HandlePublishError::TargetIdentityChanged,
        ) => PersonalInstructionsError::Conflict,
        error => error.into(),
    })
}
