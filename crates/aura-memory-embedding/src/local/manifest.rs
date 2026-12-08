use crate::{EmbeddingError, EmbeddingSpace, HybridProfile, SpaceSpec};
use aura_domain_common::{ContentHash, ContentHashAlgorithm, WorkspacePath};
use aura_memory_domain::MemoryLocalEmbeddingMemory;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

const RELEASE_MANIFEST: &str =
    include_str!("../../../../resources/models/memory-embeddings.v3.json");
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_PACKAGE_BYTES: u64 = 16 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelFile {
    pub path: WorkspacePath,
    pub license: String,
    pub bytes: u64,
    pub sha256: ContentHash,
    pub download: Download,
    #[serde(default)]
    pub authenticode: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    pub url: String,
    #[serde(default)]
    pub redirect_hosts: Vec<String>,
    pub archive: Option<ArchiveMember>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveMember {
    pub bytes: u64,
    pub sha256: ContentHash,
    pub member: WorkspacePath,
}

impl ModelFile {
    pub(super) fn download_bytes(&self) -> u64 {
        self.download.archive.as_ref().map_or(self.bytes, |archive| archive.bytes)
    }

    pub(super) fn download_hash(&self) -> &ContentHash {
        self.download.archive.as_ref().map_or(&self.sha256, |archive| &archive.sha256)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPackage {
    pub id: String,
    pub title: String,
    pub version: String,
    pub memory: MemoryLocalEmbeddingMemory,
    pub files: Vec<ModelFile>,
    pub runtime: WorkspacePath,
    pub model: WorkspacePath,
    pub tokenizer: WorkspacePath,
    pub max_tokens: usize,
    pub input_bytes: usize,
    pub dimensions: usize,
    pub query_prefix: String,
    pub note_prefix: String,
    pub pooling: String,
    pub normalization: String,
    pub quantization: String,
    pub runtime_version: String,
    pub retrieval: HybridProfile,
}

impl ModelPackage {
    pub fn installed_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.bytes).sum()
    }

    pub fn bytes(&self) -> u64 {
        self.files.iter().map(ModelFile::download_bytes).sum()
    }

    pub(super) fn space(&self, worker_version: &str) -> Result<EmbeddingSpace, EmbeddingError> {
        EmbeddingSpace::new(SpaceSpec {
            source: format!("local:{}/{}", self.id, self.version),
            model_files: self
                .files
                .iter()
                .map(|f| (f.path.as_str().into(), f.sha256.clone()))
                .collect(),
            tokenizer: self.tokenizer.as_str().into(),
            query_prefix: self.query_prefix.clone(),
            note_prefix: self.note_prefix.clone(),
            pooling: self.pooling.clone(),
            normalization: self.normalization.clone(),
            dimensions: self.dimensions,
            quantization: self.quantization.clone(),
            numeric_profile: "onnx-cpu-f32-sequential-intra1".into(),
            segment_strategy: format!(
                "utf8-paragraph-without-managed-links-v2:{}",
                self.max_tokens
            ),
            max_input_bytes: self.input_bytes,
            batch: 1,
            runtime_version: self.runtime_version.clone(),
            worker_version: Some(worker_version.to_owned()),
        })
    }
}

#[derive(Clone)]
pub struct LocalCatalog {
    pub(super) packages: BTreeMap<String, ModelPackage>,
    pub(super) fixture: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    packages: Vec<ModelPackage>,
}

impl LocalCatalog {
    pub fn package(&self, id: &str) -> Option<&ModelPackage> {
        self.packages.get(id)
    }

    pub fn release() -> Result<Self, EmbeddingError> {
        Self::parse(RELEASE_MANIFEST, false)
    }

    #[cfg(feature = "test-fixtures")]
    pub fn test_fixture(text: &str) -> Result<Self, EmbeddingError> {
        let mut value: serde_json::Value =
            serde_json::from_str(text).map_err(|_| EmbeddingError::Manifest)?;
        // Frozen offline evaluation catalogs still use the previous metadata shape.
        if value["version"] == 2 {
            value["version"] = 3.into();
            for package in value["packages"].as_array_mut().ok_or(EmbeddingError::Manifest)? {
                let old = package
                    .as_object_mut()
                    .ok_or(EmbeddingError::Manifest)?
                    .remove("license")
                    .ok_or(EmbeddingError::Manifest)?;
                package["memory"] = serde_json::json!({"loaded_bytes":0,"peak_bytes":0});
                for file in package["files"].as_array_mut().ok_or(EmbeddingError::Manifest)? {
                    file.as_object_mut()
                        .ok_or(EmbeddingError::Manifest)?
                        .insert("license".into(), old.clone());
                }
            }
        }
        Self::parse(&value.to_string(), true)
    }

    #[cfg(feature = "test-fixtures")]
    pub fn loopback_test_fixture(text: &str) -> Result<Self, EmbeddingError> {
        let catalog = Self::test_fixture(text)?;
        if catalog.packages.values().flat_map(|package| &package.files).any(|file| {
            !file.download.redirect_hosts.is_empty()
                || !Url::parse(&file.download.url)
                    .is_ok_and(|url| url.scheme() == "http" && url.host_str() == Some("127.0.0.1"))
        }) {
            return Err(EmbeddingError::Manifest);
        }
        Ok(catalog)
    }

    fn parse(text: &str, fixture: bool) -> Result<Self, EmbeddingError> {
        let manifest: Manifest =
            serde_json::from_str(text).map_err(|_| EmbeddingError::Manifest)?;
        if manifest.version != 3 {
            return Err(EmbeddingError::Manifest);
        }
        let mut packages = BTreeMap::new();
        for package in manifest.packages {
            if !valid_package(&package, fixture)
                || packages.insert(package.id.clone(), package).is_some()
            {
                return Err(EmbeddingError::Manifest);
            }
        }
        Ok(Self { packages, fixture })
    }
}

fn valid_package(package: &ModelPackage, fixture: bool) -> bool {
    let roles = [&package.runtime, &package.model, &package.tokenizer];
    if package.files.len() > roles.len()
        || (!fixture && package.files.len() != roles.len())
        || package.id.is_empty()
        || package.id.len() > 64
        || !package.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        || package.version.is_empty()
        || (!fixture && package.memory.loaded_bytes == 0)
        || package.memory.peak_bytes < package.memory.loaded_bytes
        || package.runtime_version.is_empty()
        || !(8..=8192).contains(&package.max_tokens)
        || package.query_prefix.len() > 256
        || package.note_prefix.len() > 256
        || !matches!(package.pooling.as_str(), "mean" | "cls")
        || !matches!(package.normalization.as_str(), "l2" | "none")
        || package.runtime.as_str() != "onnxruntime.dll"
        || package.retrieval.validate().is_err()
        || package.space("manifest-validation").is_err()
        || roles.iter().any(|required| !package.files.iter().any(|file| &file.path == *required))
    {
        return false;
    }
    let mut paths = BTreeSet::new();
    package.files.iter().all(|file| {
        !file.path.is_root()
            && roles.contains(&&file.path)
            && paths.insert(file.path.as_str().to_ascii_lowercase())
            && !file.path.as_str().eq_ignore_ascii_case("installation.json")
            && !file.path.as_str().to_ascii_lowercase().starts_with(".asset-")
            && valid_payload(file.bytes, &file.sha256)
            && valid_url(&file.download.url, fixture)
            && !file.license.is_empty()
            && file.download.redirect_hosts.len() <= 32
            && file.download.redirect_hosts.iter().all(|host| valid_redirect_host(host))
            && file.download.archive.as_ref().is_none_or(|archive| {
                !archive.member.is_root() && valid_payload(archive.bytes, &archive.sha256)
            })
    }) && package.bytes() <= MAX_PACKAGE_BYTES
        && package.installed_bytes() <= MAX_PACKAGE_BYTES
}

fn valid_payload(bytes: u64, hash: &ContentHash) -> bool {
    (1..=MAX_FILE_BYTES).contains(&bytes) && hash.algorithm == ContentHashAlgorithm::Sha256
}

fn valid_redirect_host(host: &str) -> bool {
    Url::parse(&format!("https://{host}/")).is_ok_and(|url| url.host_str() == Some(host))
}

fn valid_url(value: &str, fixture: bool) -> bool {
    Url::parse(value).is_ok_and(|url| {
        url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && (url.scheme() == "https"
                || fixture && url.scheme() == "http" && url.host_str() == Some("127.0.0.1"))
    })
}
