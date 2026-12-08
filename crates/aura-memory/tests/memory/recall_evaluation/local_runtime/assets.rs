use aura_domain_common::ContentHash;
use aura_memory_embedding::{
    EmbeddingError, EmbeddingSource,
    local::{LocalCatalog, LocalModels, ModelPackage, ReleaseWorker},
};
use aura_network_control::{
    CoreHttpClientGateway, InMemoryNetworkGrantStore, NetworkControlOptions,
};
use std::{
    fs,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

pub(super) const IDS: &[&str] = &[
    "e5-int8-vnni",
    "minilm-int8-avx2",
    "minilm-int8-vnni",
    "e5-f32",
    "minilm-f32",
    "e5-o4",
    "minilm-o4",
];

pub(super) const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
pub(super) type StudyResult<T> = Result<T, Box<dyn std::error::Error>>;

pub(super) struct Candidate {
    pub package: ModelPackage,
    pub catalog_sha256: String,
    pub source: Arc<dyn EmbeddingSource>,
    _models: Arc<LocalModels>,
}

impl Candidate {
    pub fn open(id: &str) -> StudyResult<Self> {
        if !IDS.contains(&id) {
            return Err("candidate must be one of the pinned package names".into());
        }
        let assets = fs::canonicalize(Path::new(REPO).join("target/memory-embedding-candidates"))?;
        let release = match std::env::var_os("AURA_N4_PROBE_RELEASE") {
            Some(path) => fs::canonicalize(path)?,
            None => assets.join("release"),
        };
        let manifest = release.join("component-manifest.json");
        let worker =
            ReleaseWorker::bind(&manifest, &ContentHash::sha256(&fs::read(&manifest)?), &release);
        let root = assets.join("packages").join(id);
        let text = fs::read_to_string(root.join("catalog.json"))?;
        let catalog = LocalCatalog::test_fixture(&text)?;
        let package =
            catalog.package(id).cloned().ok_or("candidate directory and package disagree")?;

        for file in package.files.iter().filter(|file| file.authenticode) {
            let path = root.join("installed").join(file.path.as_str());
            aura_windows_platform::authenticode::verify(&path, &fs::File::open(&path)?)?;
        }
        let catalog_sha256 = ContentHash::sha256(text.replace("\r\n", "\n").as_bytes()).hex;
        let gateway = Arc::new(CoreHttpClientGateway::new(
            Arc::new(InMemoryNetworkGrantStore::default()),
            None,
            NetworkControlOptions::default(),
        ));
        let models = LocalModels::new(
            root,
            catalog,
            gateway,
            worker,
            || None,
            |_, _, _| panic!("the offline measurement may not download assets"),
        );
        let (source, _) = models.source()?;
        Ok(Self { package, catalog_sha256, source, _models: models })
    }

    pub fn warm(&self) -> StudyResult<Duration> {
        let start = Instant::now();
        loop {
            match self.source.prepare() {
                Ok(()) => return Ok(start.elapsed()),
                Err(EmbeddingError::Pending) if start.elapsed() < Duration::from_secs(65) => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}

pub(super) fn requested_candidates() -> Vec<String> {
    std::env::var("AURA_N4_CANDIDATE")
        .ok()
        .map_or_else(|| IDS.iter().map(|id| (*id).into()).collect(), |id| vec![id])
}

pub(super) fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}
