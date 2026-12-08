use super::{
    assets::StudyResult,
    fixtures::{Corpus, Topic, fixture},
    quality::{Quality, committed, evaluate, print_quality, ready_source},
};
use aura_domain_common::ContentHash;
use aura_memory::{MemoryTestEmbedKind, MemoryTestEmbeddingIdentity, semantic::HybridProfile};
use aura_memory_embedding::{
    EmbeddingBatch, EmbeddingError, EmbeddingInput, EmbeddingKind, EmbeddingSource, EmbeddingSpace,
    EncodedInput,
};
use data::{Replay, replay_space};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::Write,
    path::Path,
    sync::{Arc, Mutex},
};

mod data;
mod selection;
#[cfg(test)]
mod tests;

const HOLDOUT: &str = "holdout-online.json";
const PROFILES: [&str; 2] = [
    "openai/text-embedding-3-small/1536.json",
    "alibaba-cn/qwen3.7-text-embedding-flash/1024.json",
];

fn research_only() -> StudyResult<bool> {
    match env::var("AURA_MEMORY_ONLINE_PURPOSE").as_deref() {
        Err(env::VarError::NotPresent) | Ok("release") => Ok(false),
        Ok("research") => Ok(true),
        _ => Err("unknown online study purpose".into()),
    }
}

fn freeze_directory(research: bool) -> &'static str {
    if research { "research-frozen-online" } else { "frozen-online" }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Split {
    Development,
    Holdout,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FrozenOnline {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    research_only: bool,
    development_sha256: String,
    development_recording_sha256: String,
    holdout_sha256: String,
    identity: MemoryTestEmbeddingIdentity,
    retrieval: HybridProfile,
}

struct Dataset {
    topics: Vec<Topic>,
    sha256: String,
}

impl Dataset {
    fn development() -> StudyResult<Self> {
        let a = committed("development.json")?;
        let b = committed("holdout.json")?;
        let mut topics = serde_json::from_slice::<Vec<Topic>>(&a)?;
        topics.extend(serde_json::from_slice::<Vec<Topic>>(&b)?);
        Ok(Self { topics, sha256: digest(&[a, b].concat()) })
    }
    fn committed(name: &str) -> StudyResult<Self> {
        let bytes = committed(name)?;
        Ok(Self { topics: serde_json::from_slice(&bytes)?, sha256: digest(&bytes) })
    }
}

impl FrozenOnline {
    fn committed() -> StudyResult<(Self, Dataset)> {
        let research = research_only()?;
        let required = PROFILES.map(|profile| format!("{}/{profile}", freeze_directory(research)));
        for path in &required {
            let sealed: Self = serde_json::from_slice(&committed(path)?)?;
            if sealed.research_only != research || freeze_path(&sealed.identity, research)? != *path
            {
                return Err("committed freeze identity or purpose mismatch".into());
            }
        }
        let frozen_path = env::var("AURA_MEMORY_ONLINE_FREEZE")?;
        if !required.contains(&frozen_path) {
            return Err("unknown online freeze path".into());
        }
        let frozen: Self = serde_json::from_slice(&committed(&frozen_path)?)?;
        let development = Dataset::development()?;
        let holdout = Dataset::committed(HOLDOUT)?;
        if frozen.development_sha256 != development.sha256
            || frozen.holdout_sha256 != holdout.sha256
        {
            return Err("the frozen datasets have changed".into());
        }
        if holdout.topics.iter().any(|held| development.topics.iter().any(|dev| held.id == dev.id))
        {
            return Err("a topic appears in both development and holdout".into());
        }
        let development_recording =
            fs::read(env::var("AURA_MEMORY_ONLINE_DEVELOPMENT_RECORDING")?)?;
        if frozen.development_recording_sha256 != digest(&development_recording) {
            return Err("the development recording has changed since freezing".into());
        }
        Replay::open(
            &development_recording,
            Split::Development,
            &development.sha256,
            Some(&frozen.identity),
        )?;
        frozen.retrieval.validate()?;
        Ok((frozen, holdout))
    }
}

#[derive(Serialize)]
struct CaptureInput {
    kind: MemoryTestEmbedKind,
    text: String,
    sha256: String,
}

struct CaptureInputs {
    space: EmbeddingSpace,
    seen: Mutex<BTreeMap<(bool, String), CaptureInput>>,
}

impl EmbeddingSource for CaptureInputs {
    fn space(&self) -> &EmbeddingSpace {
        &self.space
    }

    fn encode(&self, inputs: &[EmbeddingInput<'_>]) -> Result<EmbeddingBatch, EmbeddingError> {
        let mut seen = self.seen.lock().expect("synthetic inputs");
        let mut encoded = Vec::with_capacity(inputs.len());
        for &input in inputs {
            let is_query = matches!(input.kind, EmbeddingKind::Query);
            let hash = input.revision().hex;
            seen.entry((is_query, hash.clone())).or_insert_with(|| CaptureInput {
                kind: if is_query { MemoryTestEmbedKind::Query } else { MemoryTestEmbedKind::Note },
                text: input.text.to_owned(),
                sha256: hash,
            });
            // A nonzero placeholder drives the ordinary segment builder and query path.
            encoded.push(EncodedInput::whole(input, vec![1.0, 0.0]));
        }
        Ok(EmbeddingBatch { space_id: self.space.id().clone(), inputs: encoded })
    }
}

fn capture_inputs(topics: &[Topic], max_input_bytes: usize) -> StudyResult<Vec<CaptureInput>> {
    let source = Arc::new(CaptureInputs {
        space: replay_space(max_input_bytes, 2, "input-export")?,
        seen: Mutex::default(),
    });
    {
        let (corpus, _) = ready_source(topics, source.clone(), first_profile())?;
        evaluate(&corpus, topics, true)?;
    }
    let mut seen = source.seen.lock().expect("synthetic inputs");
    let entries = std::mem::take(&mut *seen).into_values().collect::<Vec<_>>();
    if entries.iter().any(|item| item.text.len() > max_input_bytes || item.text.trim().is_empty()) {
        return Err(
            "a compiled fixture input exceeds the selected online input limit or is blank".into()
        );
    }
    Ok(entries)
}

fn first_profile() -> HybridProfile {
    selection::grid().next().expect("start of development sweep")
}

fn stage_replay(
    topics: &[Topic],
    source: &Arc<Replay>,
    profile: HybridProfile,
) -> StudyResult<(Corpus, super::quality::Selection)> {
    let staged = ready_source(topics, source.clone(), profile);
    source.require_complete()?;
    staged
}

fn evaluate_replay(corpus: &Corpus, topics: &[Topic], source: &Replay) -> StudyResult<Quality> {
    let after = evaluate(corpus, topics, true);
    source.require_complete()?;
    after
}

fn digest(bytes: &[u8]) -> String {
    ContentHash::sha256(bytes).hex
}

fn write_new(path: &Path, value: &impl Serialize) -> StudyResult<()> {
    let mut file = File::create_new(path)?;
    serde_json::to_writer_pretty(&mut file, value)?;
    writeln!(file)?;
    Ok(())
}

#[test]
#[ignore = "exports synthetic inputs for an isolated online recording"]
fn export_online_recording_inputs() -> StudyResult<()> {
    let (split, dataset, max_input_bytes) = match env::var("AURA_MEMORY_ONLINE_SPLIT")?.as_str() {
        "development" => (
            Split::Development,
            Dataset::development()?,
            env::var("AURA_MEMORY_ONLINE_MAX_INPUT_BYTES")?.parse()?,
        ),
        "holdout" => {
            let (frozen, holdout) = FrozenOnline::committed()?;
            (Split::Holdout, holdout, usize::from(frozen.identity.max_input_bytes))
        }
        _ => return Err("choose development or holdout".into()),
    };
    let texts = capture_inputs(&dataset.topics, max_input_bytes)?;
    write_new(
        Path::new(
            &env::var_os("AURA_MEMORY_ONLINE_INPUTS")
                .ok_or("AURA_MEMORY_ONLINE_INPUTS is required")?,
        ),
        &serde_json::json!({
            "schema_version": 1, "split": split, "corpus_sha256": dataset.sha256,
            "max_input_bytes": max_input_bytes, "texts": texts,
        }),
    )
}

#[test]
#[ignore = "requires a development recording from the isolated online model"]
fn calibrate_recorded_online_development() -> StudyResult<()> {
    let development = Dataset::development()?;
    let recording = fs::read(env::var("AURA_MEMORY_ONLINE_DEVELOPMENT_RECORDING")?)?;
    let source = Arc::new(Replay::open(&recording, Split::Development, &development.sha256, None)?);
    let selected = sweep(&development, &source)?;
    println!("selected {}", serde_json::to_string(&selected)?);
    Ok(())
}

fn sweep(development: &Dataset, source: &Arc<Replay>) -> StudyResult<Option<HybridProfile>> {
    let baseline = evaluate(&Corpus::stage(&development.topics)?, &development.topics, true)?;
    let (corpus, profile) = stage_replay(&development.topics, source, first_profile())?;
    print_quality("development", "literal", None, &baseline, None, true);
    let research = research_only()?;
    let mut passing = Vec::new();
    for retrieval in selection::grid() {
        *profile.lock().expect("evaluation selection") = retrieval;
        let after = evaluate_replay(&corpus, &development.topics, source)?;
        print_quality(
            "development",
            &source.identity.model,
            Some(retrieval),
            &after,
            Some(&baseline),
            false,
        );
        let eligible =
            if research { after.research_candidate(&baseline) } else { after.qualifies(&baseline) };
        if eligible {
            passing.push((retrieval, after.online_rank()));
        }
    }
    Ok(selection::choose(passing))
}

fn freeze_path(identity: &MemoryTestEmbeddingIdentity, research: bool) -> StudyResult<String> {
    let suffix = format!(
        "{}/{}/{}.json",
        identity.catalog_provider_id, identity.catalog_model_id, identity.dimensions
    );
    if !PROFILES.contains(&suffix.as_str()) {
        return Err("online model not part of the frozen comparison".into());
    }
    Ok(format!("{}/{suffix}", freeze_directory(research)))
}

#[test]
#[ignore = "uses the chosen development profile to produce a freeze file for review and commit"]
fn freeze_recorded_online_profile() -> StudyResult<()> {
    let development = Dataset::development()?;
    let holdout_sha256 = digest(&committed(HOLDOUT)?);
    let recording = fs::read(env::var("AURA_MEMORY_ONLINE_DEVELOPMENT_RECORDING")?)?;
    let source = Arc::new(Replay::open(&recording, Split::Development, &development.sha256, None)?);
    let retrieval =
        sweep(&development, &source)?.ok_or("no online profile meets the retention rule")?;
    println!("selected {}", serde_json::to_string(&retrieval)?);
    if let Ok(expected) = env::var("AURA_MEMORY_ONLINE_PROFILE")
        && serde_json::from_str::<HybridProfile>(&expected)?.validate()? != retrieval
    {
        return Err("AURA_MEMORY_ONLINE_PROFILE disagrees with the selected profile".into());
    }
    let baseline = evaluate(&Corpus::stage(&development.topics)?, &development.topics, true)?;
    let (corpus, _) = stage_replay(&development.topics, &source, retrieval)?;
    let after = evaluate_replay(&corpus, &development.topics, &source)?;
    print_quality("development", "literal", None, &baseline, None, true);
    print_quality(
        "development",
        &source.identity.model,
        Some(retrieval),
        &after,
        Some(&baseline),
        true,
    );
    let research = research_only()?;
    let path = fixture(&freeze_path(&source.identity, research)?);
    fs::create_dir_all(path.parent().ok_or("freeze file parent missing")?)?;
    write_new(
        &path,
        &FrozenOnline {
            research_only: research,
            development_sha256: development.sha256,
            development_recording_sha256: digest(&recording),
            holdout_sha256,
            identity: source.identity.clone(),
            retrieval,
        },
    )
}

#[test]
#[ignore = "requires the committed online profile and a separate holdout recording"]
fn evaluate_frozen_recorded_online_holdout() -> StudyResult<()> {
    let (frozen, holdout) = FrozenOnline::committed()?;
    let recording = fs::read(env::var("AURA_MEMORY_ONLINE_HOLDOUT_RECORDING")?)?;
    let source = Arc::new(Replay::open(
        &recording,
        Split::Holdout,
        &holdout.sha256,
        Some(&frozen.identity),
    )?);
    let before = evaluate(&Corpus::stage(&holdout.topics)?, &holdout.topics, true)?;
    let (corpus, _) = stage_replay(&holdout.topics, &source, frozen.retrieval)?;
    let after = evaluate_replay(&corpus, &holdout.topics, &source)?;
    print_quality("holdout", "literal", None, &before, None, true);
    print_quality(
        "holdout",
        &source.identity.model,
        Some(frozen.retrieval),
        &after,
        Some(&before),
        true,
    );
    Ok(())
}
