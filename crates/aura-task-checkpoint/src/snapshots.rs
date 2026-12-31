use super::*;
use aura_windows_platform::NativeFileAccess;
use aura_workspace::WorkspaceError;
use std::io::Read;

pub(super) const LIMIT: u64 = 1024 * 1024;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub id: Option<FileIdentity>,
    pub text: Option<String>,
}

impl Snapshot {
    pub fn hash(&self) -> Option<ContentHash> {
        self.text.as_deref().map(|s| ContentHash::blake3(s.as_bytes()))
    }
}

pub(super) fn eligible(path: &WorkspacePath) -> bool {
    path.as_str().split('/').all(|part| {
        let name = part.to_lowercase();
        !matches!(
            name.as_str(),
            ".git"
                | ".ssh"
                | ".gnupg"
                | ".aws"
                | ".npmrc"
                | ".netrc"
                | "id_rsa"
                | "id_ed25519"
                | "credentials"
                | "secrets"
                | "cookies"
        ) && !name.starts_with(".env")
            && !name.contains("credential")
            && !name.contains("secret")
            && ![".key", ".pem", ".p12", ".pfx", ".kdbx", ".jks", ".der", ".sqlite", ".db", ".crt"]
                .iter()
                .any(|ext| name.ends_with(ext))
    })
}

pub(super) fn read(resolver: &SecurePathResolver, path: &WorkspacePath) -> Result<Snapshot> {
    resolver.verify_root_identity()?;
    let mut verified = match resolver.open_existing(path, NativeFileAccess::Read) {
        Err(WorkspaceError::NotFound { .. }) => return Ok(Snapshot { id: None, text: None }),
        other => other?,
    };
    let meta = verified.file.info();
    ensure!(
        !meta.is_directory && !meta.is_reparse_point && meta.number_of_links == 1,
        "checkpoint.file_type"
    );
    let id = Some(aura_workspace::domain_identity(&meta.identity));
    let mut bytes = Vec::new();
    verified.file.file_mut().take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT && !bytes.contains(&0), "checkpoint.binary_or_large");
    let text = String::from_utf8(bytes)?;
    ensure!(!sensitive(&text), "checkpoint.secret");
    Ok(Snapshot { id, text: Some(text) })
}

/// Bound the binary postimage by the original bytes. No predicted text is
/// persisted. Read only an admitted copy/move source and verify its digest.
pub(super) fn projected_bytes(
    resolver: &SecurePathResolver,
    target: &CheckpointTarget<'_>,
) -> Result<usize> {
    let source;
    let text = match target.input {
        CheckpointInput::Absent | CheckpointInput::Recycle(_) => {
            ensure!(target.after.is_none(), "checkpoint.unknown_source");
            return Ok(0);
        }
        CheckpointInput::Bytes(bytes) => {
            ensure!(
                bytes.len() as u64 <= LIMIT && !bytes.contains(&0),
                "checkpoint.binary_or_large"
            );
            std::str::from_utf8(bytes)?
        }
        CheckpointInput::Source(path) => {
            source = read(resolver, path)?;
            ensure!(source.hash() == target.after, "checkpoint.source_changed");
            source.text.as_deref().ok_or_else(|| anyhow::anyhow!("checkpoint.source_missing"))?
        }
    };
    Ok(text.len())
}

fn sensitive(text: &str) -> bool {
    // Scan whole records first, including embedded tokens and credentials after other keys.
    if aura_secret_scanner::detect_text(text).is_some() {
        return true;
    }
    text.lines().any(|line| {
        if line.contains("PRIVATE KEY-----")
            || line.contains("AKIA")
            || line.contains("ghp_")
            || line.contains("sk-proj-")
        {
            return true;
        }
        let Some((key, value)) = line.split_once(['=', ':']) else { return false };
        let key = key.to_ascii_lowercase();
        let v = value.trim_matches(|c: char| c.is_whitespace() || matches!(c, '\"' | '\'' | ','));
        v.len() >= 8
            && !v.contains("process.env")
            && !v.starts_with('$')
            && ["password", "secret", "token", "api_key", "apikey", "api-key", "authorization"]
                .iter()
                .any(|s| key.contains(s))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_records_exclude_shared_detector_patterns_even_without_a_named_field() {
        let synthetic = ["sk", &"dummy".repeat(6)].join("-");
        assert!(sensitive(&format!("text contains {synthetic} at end")));
        assert!(!sensitive("const count = Number(process.env.COUNT)"));
    }
}
