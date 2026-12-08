use crate::EmbeddingError;
use aura_domain_common::{ContentHash, ContentHashAlgorithm};
use aura_memory_domain::embedding_worker::CRT_LIBRARIES;
use aura_runtime_contract::{BuildComponentKind, BuildComponentManifest};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub const WORKER_EXECUTABLE: &str = "aura-memory-embedding-worker.exe";

/// Kinds no other component has used. Ones of their own would keep installed versions from
/// reading an update's manifest (scripts/release/layout.mjs).
const WORKER_KIND: BuildComponentKind = BuildComponentKind::WebRuntime;
const CRT_KIND: BuildComponentKind = BuildComponentKind::Chromium;

/// The manifest bytes and component root are those authenticated at Core startup.
/// The release identity only authenticates the executable; the embedding space names its
/// numerics instead, so a rebuild of unchanged inference code keeps the stored vectors.
#[derive(Clone)]
pub struct ReleaseWorker {
    path: PathBuf,
    hash: ContentHash,
    pub(super) crt_hashes: [String; 4],
}

impl ReleaseWorker {
    pub fn bind(
        manifest: &Path,
        manifest_hash: &ContentHash,
        component_root: &Path,
    ) -> Result<Self, EmbeddingError> {
        let bytes = fs::read(manifest).map_err(unverified)?;
        if &ContentHash::sha256(&bytes) != manifest_hash || !component_root.is_absolute() {
            return Err(EmbeddingError::WorkerUnverified);
        }
        let manifest: BuildComponentManifest =
            serde_json::from_slice(&bytes).map_err(unverified)?;
        let mut entries = manifest.components.iter().filter(|entry| entry.kind == WORKER_KIND);
        let entry = entries.next().ok_or(EmbeddingError::WorkerUnverified)?;
        if entries.next().is_some()
            || entry.relative_path != WORKER_EXECUTABLE
            || entry.component_id != "aura-memory-embedding-worker"
            || entry.content_hash.algorithm != ContentHashAlgorithm::Sha256
        {
            return Err(EmbeddingError::WorkerUnverified);
        }
        let mut crt_hashes = std::array::from_fn(|_| String::new());
        for (name, hash) in CRT_LIBRARIES.into_iter().zip(&mut crt_hashes) {
            let id = format!("aura-memory-crt-{}", name.trim_end_matches(".dll"));
            let mut entries = manifest.components.iter().filter(|entry| entry.component_id == id);
            let component = entries.next().ok_or(EmbeddingError::CrtMissing)?;
            if entries.next().is_some()
                || component.kind != CRT_KIND
                || component.relative_path != name
                || component.content_hash.algorithm != ContentHashAlgorithm::Sha256
            {
                return Err(EmbeddingError::CrtUnverified);
            }
            hash.clone_from(&component.content_hash.hex);
        }
        Ok(Self {
            path: component_root.join(WORKER_EXECUTABLE),
            hash: entry.content_hash.clone(),
            crt_hashes,
        })
    }

    pub(super) fn verify(&self) -> Result<(PathBuf, File), EmbeddingError> {
        let root = self.path.parent().ok_or(EmbeddingError::WorkerUnverified)?;
        let root = super::files::checked_directory(root).map_err(unverified)?;
        let path = root.join(WORKER_EXECUTABLE);
        let actual = fs::canonicalize(&path).map_err(unverified)?;
        let metadata = fs::symlink_metadata(&path).map_err(unverified)?;
        if actual != path || super::files::unsafe_entry(&metadata) || !metadata.is_file() {
            return Err(EmbeddingError::WorkerUnverified);
        }
        let mut file = super::files::open_read_pinned(&path).map_err(unverified)?;
        let mut digest = Sha256::new();
        io::copy(&mut file, &mut digest).map_err(unverified)?;
        if format!("{:x}", digest.finalize()) != self.hash.hex {
            return Err(EmbeddingError::WorkerUnverified);
        }
        Ok((path, file))
    }
}

fn unverified<T>(_: T) -> EmbeddingError {
    EmbeddingError::WorkerUnverified
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_worker_requires_the_authentic_manifest_and_unchanged_component_bytes() {
        let temp = tempfile::tempdir().expect("isolated manifest and worker");
        let root = temp.path().canonicalize().expect("absolute");
        let executable = root.join(WORKER_EXECUTABLE);
        let fixture_bytes = b"fixture executable bytes";
        fs::write(&executable, fixture_bytes).expect("worker fixture");
        let recorded = serde_json::json!({
            "manifest_version":{"major":1,"minor":7},
            "bundle_namespace":"aura.desktop.development.01arz3ndektsv4rrffq69g5fav",
            "release_bundle_id":"rel_00000000000000000000000000",
            "release_channel":"Nightly",
            "product_version":"0.0.0", "build_commit":"0".repeat(40),
            "target_triple":"x86_64-pc-windows-msvc",
            "components":[{
                "component_id":"aura-memory-embedding-worker","kind":"web_runtime",
                "version":"0.0.0","relative_path":WORKER_EXECUTABLE,
                "content_hash":ContentHash::sha256(fixture_bytes),"protocol_version":null
            }]
        });
        let bytes = serde_json::to_vec(&with_crt(recorded)).expect("manifest bytes");
        let manifest = root.join("component-manifest.json");
        fs::write(&manifest, &bytes).expect("fixture manifest");
        let hash = ContentHash::sha256(&bytes);
        let binding = ReleaseWorker::bind(&manifest, &hash, &root).expect("bound release");
        assert!(binding.verify().is_ok());
        fs::write(&executable, b"modified executable contents").expect("tamper with fixture");
        assert!(matches!(binding.verify(), Err(EmbeddingError::WorkerUnverified)));
        fs::write(&manifest, [bytes.as_slice(), b" "].concat()).expect("mutate bound manifest");
        assert!(matches!(
            ReleaseWorker::bind(&manifest, &hash, &root),
            Err(EmbeddingError::WorkerUnverified)
        ));
    }

    #[test]
    fn a_new_release_of_the_same_worker_numerics_keeps_the_embedding_space() {
        use crate::EmbeddingSource as _;
        let space = |product: &str, executable: &[u8]| {
            let temp = tempfile::tempdir().expect("isolated release");
            let root = temp.path().canonicalize().expect("absolute");
            fs::write(root.join(WORKER_EXECUTABLE), executable).expect("worker build");
            let bytes = serde_json::to_vec(&with_crt(manifest(product, executable)))
                .expect("manifest bytes");
            let path = root.join("component-manifest.json");
            fs::write(&path, &bytes).expect("release manifest");
            let worker = ReleaseWorker::bind(&path, &ContentHash::sha256(&bytes), &root);
            assert!(worker.is_ok(), "bound release");
            let source = super::super::worker::WorkerSource::new(root, package(), worker)
                .expect("release source");
            source.space().clone()
        };
        let first = space("0.4.0", b"first worker build");
        let second = space("0.5.0", b"rebuilt worker with unchanged numerics");
        assert_eq!(first.id(), second.id());
        assert_eq!(
            first.spec().worker_version.as_deref(),
            Some(aura_memory_domain::embedding_worker::WORKER_NUMERICS)
        );
    }

    fn manifest(product: &str, executable: &[u8]) -> serde_json::Value {
        serde_json::json!({
            "manifest_version":{"major":1,"minor":7},
            "bundle_namespace":"aura.desktop.development.01arz3ndektsv4rrffq69g5fav",
            "release_bundle_id":"rel_00000000000000000000000000",
            "release_channel":"Nightly",
            "product_version":product, "build_commit":"0".repeat(40),
            "target_triple":"x86_64-pc-windows-msvc",
            "components":[{
                "component_id":"aura-memory-embedding-worker","kind":"web_runtime",
                "version":product,"relative_path":WORKER_EXECUTABLE,
                "content_hash":ContentHash::sha256(executable),"protocol_version":null
            }]
        })
    }

    fn with_crt(mut manifest: serde_json::Value) -> serde_json::Value {
        let entries = manifest["components"].as_array_mut().expect("component list");
        entries.extend(CRT_LIBRARIES.map(|name| {
            serde_json::json!({
                "component_id": format!("aura-memory-crt-{}", name.trim_end_matches(".dll")),
                "kind": "chromium",
                "version": "14.44.35211.0",
                "relative_path": name,
                "content_hash": ContentHash::sha256(name.as_bytes()),
                "protocol_version": null
            })
        }));
        manifest
    }

    fn package() -> super::super::ModelPackage {
        let payload = b"space fixture";
        serde_json::from_value(serde_json::json!({
            "id":"fixture", "title":"Fixture", "version":"1", "memory":{"loaded_bytes":0,"peak_bytes":0},
            "files":[{"path":"onnxruntime.dll", "license":"fixture", "download":{"url":"https://example.invalid/r"},
                "bytes":payload.len(), "sha256":ContentHash::sha256(payload)}],
            "runtime":"onnxruntime.dll", "model":"onnxruntime.dll", "tokenizer":"onnxruntime.dll",
            "max_tokens":128,"input_bytes":512,"dimensions":2,"query_prefix":"","note_prefix":"",
            "pooling":"mean","normalization":"l2","quantization":"f32","runtime_version":"fixture",
            "retrieval":{"minimum_cosine":0.8,"rrf_k":60,"aggregation":"maximum"}
        }))
        .expect("package-shaped fixture")
    }
}
