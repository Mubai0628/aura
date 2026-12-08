use super::{normalize, *};
use crate::{MAX_NOTE_BYTES, MemoryDocument, VaultScope};
use serde_json::Value;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

pub const MAX_STRUCTURED_EVIDENCE_BYTES: usize = 32 * 1024;

pub(super) struct SourceText<'a> {
    body: Cow<'a, str>,
    title: String,
}

impl<'a> SourceText<'a> {
    pub(super) fn of(note: &'a MemoryDocument) -> Self {
        let body = if note.body.contains("\r\n") {
            Cow::Owned(note.body.replace("\r\n", "\n"))
        } else {
            Cow::Borrowed(note.body.as_str())
        };
        Self { body, title: note.title() }
    }

    pub(super) fn hash(&self) -> ContentHash {
        let mut bytes = Vec::with_capacity(self.body.len() + self.title.len() + 8);
        bytes.extend_from_slice(&(self.title.len() as u64).to_be_bytes());
        bytes.extend_from_slice(self.title.as_bytes());
        bytes.extend_from_slice(self.body.as_bytes());
        ContentHash::sha256(&bytes)
    }

    pub(super) fn locate(&self, field: QuoteField, quote: &str) -> Option<Option<QuoteSpan>> {
        if quote.trim().is_empty() || quote.len() > normalize::MAX_QUOTE_BYTES {
            return None;
        }
        let field_text = match field {
            QuoteField::Body => self.body.as_ref(),
            QuoteField::Title if self.body.contains(quote) => &self.title,
            QuoteField::Title => return None,
        };
        let start = field_text.find(quote)?;
        let next_boundary = start + quote.chars().next()?.len_utf8();
        if field_text[next_boundary..].contains(quote) {
            return Some(None);
        }
        Some(Some(QuoteSpan {
            utf8_start: u32::try_from(start).ok()?,
            utf8_end: u32::try_from(start + quote.len()).ok()?,
        }))
    }

    fn validate_quotes(&self, quotes: &[StructureQuote]) -> bool {
        (1..=normalize::MAX_QUOTES).contains(&quotes.len())
            && quotes.iter().all(|excerpt| {
                self.locate(excerpt.field, &excerpt.quote) == Some(excerpt.span)
                    && aura_secret_scanner::detect_text(&excerpt.quote).is_none()
            })
    }
}

impl MemoryDocument {
    /// Seal a proposal for this note. A missing or unusable proposal preserves its old scalar.
    pub fn apply_structure_proposal(
        &mut self,
        scope: VaultScope,
        proposal: &StructuredEvidenceProposal,
        run_id: Option<&str>,
    ) -> Vec<StructuredEvidenceIssue> {
        let issue = |reason| StructuredEvidenceIssue {
            memory_id: self.metadata.id,
            field: "structured_evidence".into(),
            reason,
        };
        if self.metadata.structured_property().is_some_and(|property| {
            property_version(property)
                .is_some_and(|version| version != u64::from(SOURCE_SCHEMA_VERSION))
        }) {
            return vec![issue(StructureIssueReason::UnsupportedVersion)];
        }
        let available = crate::render(self)
            .ok()
            .map_or(0, |raw| {
                MAX_NOTE_BYTES
                    .saturating_sub(raw.len())
                    .saturating_add(self.metadata.structured_property().map_or(0, str::len))
            })
            .min(MAX_STRUCTURED_EVIDENCE_BYTES);
        let (source, mut issues) = normalize::normalize(self, scope, proposal, run_id, available);
        let Some(source) = source else { return issues };
        let quoted = serde_json::to_string(&source).and_then(|raw| serde_json::to_string(&raw));
        match quoted {
            Ok(quoted) if quoted.len() + "aura_structured_evidence: \n".len() <= available => {
                self.metadata.put_structured_property(quoted);
            }
            _ => issues.push(issue(StructureIssueReason::Limit)),
        }
        issues
    }

    pub fn structured_evidence(&self, scope: VaultScope) -> StructuredEvidenceView {
        let view = |state| StructuredEvidenceView { state, declaration: None };
        let Some(property) = self.metadata.structured_property() else {
            return view(StructureState::Missing);
        };
        if self.metadata.scope != scope.scope() {
            return view(StructureState::Invalid);
        }
        let Some(mut raw) = read_property(property) else {
            return view(StructureState::Invalid);
        };
        let version = raw["schema_version"].as_u64();
        if version != Some(u64::from(SOURCE_SCHEMA_VERSION)) {
            return view(if version.is_some() {
                StructureState::UnsupportedVersion
            } else {
                StructureState::Invalid
            });
        }
        let Ok(input) = StructureInput::deserialize(&raw["input"]) else {
            return view(StructureState::Invalid);
        };
        if input.canonicalization_version != CANONICALIZATION_VERSION {
            return view(StructureState::UnsupportedVersion);
        }
        let text = SourceText::of(self);
        if input.title_body_sha256 != text.hash() {
            return view(StructureState::Stale);
        }

        let subjects = decode_items::<StructuredSubject>(&mut raw["subjects"], &text);
        let events = decode_items::<StructuredEvent>(&mut raw["events"], &text);
        let engineering_mentions =
            decode_items::<EngineeringMention>(&mut raw["engineering_mentions"], &text);
        let Ok(mut evidence) = StructuredEvidence::deserialize(raw) else {
            return view(StructureState::Invalid);
        };
        if evidence.producer.extractor_version != EXTRACTOR_VERSION {
            return view(StructureState::UnsupportedVersion);
        }
        evidence.subjects = subjects;
        evidence.events = events;
        evidence.engineering_mentions = engineering_mentions;
        check_scope_and_references(&mut evidence, scope, &text);
        let all_quotes = evidence
            .subjects
            .iter()
            .flat_map(|item| &item.evidence)
            .chain(evidence.events.iter().flat_map(|item| &item.evidence))
            .chain(evidence.engineering_mentions.iter().flat_map(|item| &item.evidence));
        let mut quotes = all_quotes.peekable();
        if quotes.peek().is_none() {
            return view(StructureState::Invalid);
        }
        let state = if quotes.any(|quote| quote.span.is_some()) {
            StructureState::Bound
        } else {
            StructureState::Unbound
        };
        StructuredEvidenceView { state, declaration: Some(evidence) }
    }
}

impl MemorySourceTimes {
    /// Repair placeholders stay unknown until a write changes the original field.
    pub fn from_metadata(metadata: &crate::MemoryMetadata, unknown: &[String]) -> Self {
        let known = |field: &str| !unknown.iter().any(|name| name == field);
        Self {
            created_at: known("created_at").then_some(metadata.created_at),
            updated_at: known("updated_at").then_some(metadata.updated_at),
            last_confirmed_at: metadata.last_confirmed_at.filter(|_| known("last_confirmed_at")),
        }
    }
}

fn read_property(property: &str) -> Option<Value> {
    if property.len() > MAX_STRUCTURED_EVIDENCE_BYTES {
        return None;
    }
    let (_, value) = property.split_once(':')?;
    let decoded: String =
        serde_json::from_str(crate::frontmatter::strip_comment(value).trim()).ok()?;
    serde_json::from_str(&decoded).ok()
}

fn property_version(property: &str) -> Option<u64> {
    read_property(property)?["schema_version"].as_u64()
}

fn decode_items<T: for<'de> Deserialize<'de> + Serialize + Excerpts>(
    raw: &mut Value,
    text: &SourceText<'_>,
) -> Vec<T> {
    let previous = std::mem::replace(raw, Value::Array(vec![]));
    previous
        .as_array()
        .into_iter()
        .flatten()
        .take(normalize::MAX_ITEMS)
        .filter_map(|value| {
            let item = T::deserialize(value).ok()?;
            if aura_secret_scanner::detect_text(&serde_json::to_string(&item).ok()?).is_some()
                || !text.validate_quotes(item.quotes())
            {
                return None;
            }
            Some(item)
        })
        .collect()
}

trait Excerpts {
    fn quotes(&self) -> &[StructureQuote];
}
impl Excerpts for StructuredSubject {
    fn quotes(&self) -> &[StructureQuote] {
        &self.evidence
    }
}
impl Excerpts for StructuredEvent {
    fn quotes(&self) -> &[StructureQuote] {
        &self.evidence
    }
}
impl Excerpts for EngineeringMention {
    fn quotes(&self) -> &[StructureQuote] {
        &self.evidence
    }
}

fn check_scope_and_references(
    evidence: &mut StructuredEvidence,
    scope: VaultScope,
    text: &SourceText<'_>,
) {
    let workspace = match scope {
        VaultScope::Global => None,
        VaultScope::Project { workspace_id } => Some(workspace_id),
    };
    let mut subjects = BTreeSet::new();
    evidence.subjects.retain_mut(|subject| {
        // The trusted Vault decides the namespace. Hints do not identify other projects.
        subject.workspace_id = if subject.kind_hint == "code_object" { workspace } else { None };
        normalize::local_id(&subject.local_mention_id).is_ok()
            && normalize::hint(&subject.label).is_ok()
            && normalize::hint(&subject.kind_hint).is_ok()
            && valid_hints([
                &subject.namespace_hint,
                &subject.source_identity_hint,
                &subject.focus_hint,
            ])
            && subject.aliases.len() <= normalize::MAX_LIST
            && subject.aliases.iter().all(|name| normalize::hint(name).is_ok())
            && subjects.insert(subject.local_mention_id.clone())
    });
    evidence.engineering_mentions.retain_mut(|object| {
        object.workspace_id = workspace;
        normalize::hint(&object.path_or_symbol).is_ok()
            && valid_hints([&object.repository_hint])
            && normalize::valid_engineering_name(&object.path_or_symbol)
            && object.evidence.iter().any(|quote| quote.quote.contains(&object.path_or_symbol))
    });
    let mut events = BTreeSet::new();
    evidence.events.retain(|event| {
        normalize::local_id(&event.local_event_id).is_ok()
            && normalize::hint(&event.event_kind_hint).is_ok()
            && valid_hints([&event.source_event_identity_hint])
            && events.insert(event.local_event_id.clone())
    });
    let parents = evidence
        .events
        .iter()
        .map(|event| (event.local_event_id.clone(), event.parent_event_local_ref.clone()))
        .collect::<BTreeMap<_, _>>();
    for event in &mut evidence.events {
        event.participant_mentions.truncate(normalize::MAX_LIST);
        event.participant_mentions.retain(|id| subjects.contains(id));
        event.parent_event_local_ref = event
            .parent_event_local_ref
            .take()
            .filter(|parent| normalize::valid_parent(&event.local_event_id, parent, &parents));
        event.occurrence_interval =
            event.occurrence_interval.take().filter(|time| time.start <= time.end);
        event.phase_time = event.phase_time.take().filter(|time| time.start <= time.end);
        event.conditions.truncate(normalize::MAX_LIST);
        event.conditions.retain(|item| {
            normalize::hint(&item.label).is_ok() && text.validate_quotes(&item.evidence)
        });
    }
}

fn valid_hints<'a>(hints: impl IntoIterator<Item = &'a Option<String>>) -> bool {
    hints.into_iter().flatten().all(|hint| normalize::hint(hint).is_ok())
}
