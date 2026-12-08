use super::{proposal::*, source::SourceText, *};
use crate::{MemoryDocument, VaultScope};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const MAX_ITEMS: usize = 16;
pub(super) const MAX_QUOTE_BYTES: usize = 512;
pub(super) const MAX_QUOTES: usize = 4;
const MAX_HINT_BYTES: usize = 256;
pub(super) const MAX_LIST: usize = 8;
type Reason = StructureIssueReason;
type Check<T> = Result<T, Reason>;

pub(super) fn normalize(
    note: &MemoryDocument,
    scope: VaultScope,
    proposal: &StructuredEvidenceProposal,
    run_id: Option<&str>,
    available: usize,
) -> (Option<StructuredEvidence>, Vec<StructuredEvidenceIssue>) {
    let mut issues = Issues { memory_id: note.metadata.id, entries: vec![] };
    let Some(root) = proposal.0.as_object() else {
        issues.add("structured_evidence", Reason::InvalidShape);
        return (None, issues.entries);
    };
    if root
        .keys()
        .any(|key| !matches!(key.as_str(), "subjects" | "events" | "engineering_mentions"))
    {
        // Diagnostics never echo untrusted field names.
        issues.add("structured_evidence", Reason::InvalidShape);
    }
    let text = SourceText::of(note);
    let workspace_id = match scope {
        VaultScope::Global => None,
        VaultScope::Project { workspace_id } => Some(workspace_id),
    };
    let mut remaining = available.saturating_sub(768);
    let mut subjects = Vec::new();
    let mut accepted_subject_ids = BTreeSet::new();
    issues.items(root.get("subjects"), "subjects", |raw, _, _| {
        let item: SubjectProposal = decode(raw)?;
        let id = local_id(&item.local_mention_id)?;
        if accepted_subject_ids.contains(id) {
            return Err(Reason::DuplicateId);
        }
        let kind_hint = hint(&item.kind_hint)?.to_lowercase();
        let subject = StructuredSubject {
            local_mention_id: id.to_owned(),
            workspace_id: (kind_hint == "code_object").then_some(workspace_id).flatten(),
            kind_hint,
            label: hint(&item.label)?,
            namespace_hint: optional_hint(item.namespace_hint)?,
            source_identity_hint: optional_hint(item.source_identity_hint)?,
            role: item.role,
            focus_hint: optional_hint(item.focus_hint)?,
            aliases: aliases(item.aliases)?,
            evidence: quotes(&text, item.evidence)?,
        };
        reserve(&mut remaining, &subject)?;
        accepted_subject_ids.insert(id.to_owned());
        subjects.push(subject);
        Ok(())
    });

    let mut events = Vec::new();
    let mut seen_events = BTreeSet::new();
    issues.items(root.get("events"), "events", |raw, field, issues| {
        let item: EventProposal = decode(raw)?;
        let id = local_id(&item.local_event_id)?.to_owned();
        if seen_events.contains(&id) {
            return Err(Reason::DuplicateId);
        }
        let mut event = StructuredEvent {
            local_event_id: id,
            event_kind_hint: hint(&item.event_kind_hint)?.to_lowercase(),
            granularity_hint: item.granularity_hint,
            parent_event_local_ref: item.parent_event_local_ref.filter(|parent| {
                if local_id(parent).is_ok() {
                    true
                } else {
                    issues
                        .add(&format!("{field}.parent_event_local_ref"), Reason::UnknownReference);
                    false
                }
            }),
            source_event_identity_hint: optional_hint(item.source_event_identity_hint)?,
            participant_mentions: vec![],
            occurrence_interval: interval(
                item.occurrence_interval,
                field,
                "occurrence_interval",
                issues,
            ),
            phase_time: interval(item.phase_time, field, "phase_time", issues),
            conditions: vec![],
            evidence: quotes(&text, item.evidence)?,
        };
        if item.participant_mentions.len() > MAX_LIST {
            issues.add(&format!("{field}.participant_mentions"), Reason::Limit);
        }
        for (index, participant) in item.participant_mentions.iter().take(MAX_LIST).enumerate() {
            if let Some(id) = participant.as_str().filter(|id| accepted_subject_ids.contains(*id)) {
                if !event.participant_mentions.iter().any(|existing| existing == id) {
                    event.participant_mentions.push(id.to_owned());
                }
            } else {
                issues.add(
                    &format!("{field}.participant_mentions[{index}]"),
                    Reason::UnknownReference,
                );
            }
        }
        if item.conditions.len() > MAX_LIST {
            issues.add(&format!("{field}.conditions"), Reason::Limit);
        }
        for (index, raw) in item.conditions.iter().take(MAX_LIST).enumerate() {
            match condition(&text, raw) {
                Ok(condition) => event.conditions.push(condition),
                Err(reason) => issues.add(&format!("{field}.conditions[{index}]"), reason),
            }
        }
        reserve(&mut remaining, &event)?;
        seen_events.insert(event.local_event_id.clone());
        events.push((field.to_owned(), event));
        Ok(())
    });
    let parents: BTreeMap<_, _> = events
        .iter()
        .map(|(_, event)| (event.local_event_id.clone(), event.parent_event_local_ref.clone()))
        .collect();
    for (field, event) in &mut events {
        if event
            .parent_event_local_ref
            .as_ref()
            .is_some_and(|parent| !valid_parent(&event.local_event_id, parent, &parents))
        {
            event.parent_event_local_ref = None;
            issues.add(&format!("{field}.parent_event_local_ref"), Reason::UnknownReference);
        }
    }

    let mut engineering_mentions = Vec::new();
    issues.items(root.get("engineering_mentions"), "engineering_mentions", |raw, _, _| {
        let item: EngineeringProposal = decode(raw)?;
        let path_or_symbol = hint(&item.path_or_symbol)?;
        if !valid_engineering_name(&path_or_symbol) {
            return Err(Reason::InvalidShape);
        }
        let evidence = quotes(&text, item.evidence)?;
        if !evidence.iter().any(|excerpt| excerpt.quote.contains(&path_or_symbol)) {
            return Err(Reason::QuoteNotFound);
        }
        let mention = EngineeringMention {
            path_or_symbol,
            repository_hint: optional_hint(item.repository_hint)?,
            workspace_id,
            evidence,
        };
        reserve(&mut remaining, &mention)?;
        engineering_mentions.push(mention);
        Ok(())
    });
    let declaration =
        !(subjects.is_empty() && events.is_empty() && engineering_mentions.is_empty());
    let source = declaration.then(|| StructuredEvidence {
        schema_version: SOURCE_SCHEMA_VERSION,
        artifact_id: ArtifactId::new(),
        producer: StructureProducer {
            maintenance_run_id: run_id.map(str::to_owned),
            extractor_version: EXTRACTOR_VERSION,
        },
        input: StructureInput {
            canonicalization_version: CANONICALIZATION_VERSION,
            title_body_sha256: text.hash(),
        },
        subjects,
        events: events.into_iter().map(|(_, event)| event).collect(),
        engineering_mentions,
    });
    (source, issues.entries)
}

struct Issues {
    memory_id: MemoryId,
    entries: Vec<StructuredEvidenceIssue>,
}

impl Issues {
    fn add(&mut self, field: &str, reason: Reason) {
        self.entries.push(StructuredEvidenceIssue {
            memory_id: self.memory_id,
            field: field.to_owned(),
            reason,
        });
    }

    fn items(
        &mut self,
        raw: Option<&Value>,
        name: &str,
        mut check: impl FnMut(&Value, &str, &mut Self) -> Check<()>,
    ) {
        let Some(raw) = raw else { return };
        let Some(items) = raw.as_array() else {
            self.add(name, Reason::InvalidShape);
            return;
        };
        if items.len() > MAX_ITEMS {
            self.add(name, Reason::Limit);
        }
        for (index, item) in items.iter().take(MAX_ITEMS).enumerate() {
            let field = format!("{name}[{index}]");
            if let Err(reason) = check(item, &field, self) {
                self.add(&field, reason);
            }
        }
    }
}

fn decode<T: DeserializeOwned>(raw: &Value) -> Check<T> {
    T::deserialize(raw).map_err(|_| Reason::InvalidShape)
}

pub(super) fn hint(raw: &str) -> Check<String> {
    let value = raw.trim();
    if value.is_empty() || value.len() > MAX_HINT_BYTES || value.chars().any(char::is_control) {
        return Err(Reason::InvalidShape);
    }
    if aura_secret_scanner::detect_text(value).is_some() {
        return Err(Reason::Credential);
    }
    Ok(value.to_owned())
}

pub(super) fn local_id(id: &str) -> Check<&str> {
    if id.is_empty()
        || id.len() > 64
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(Reason::InvalidShape);
    }
    if aura_secret_scanner::detect_text(id).is_some() {
        return Err(Reason::Credential);
    }
    Ok(id)
}

fn optional_hint(raw: Option<String>) -> Check<Option<String>> {
    raw.as_deref().map(hint).transpose()
}

fn aliases(raw: Vec<String>) -> Check<Vec<String>> {
    if raw.len() > MAX_LIST {
        return Err(Reason::Limit);
    }
    raw.iter()
        .map(|value| hint(value))
        .collect::<Check<BTreeSet<_>>>()
        .map(|values| values.into_iter().collect())
}

fn quotes(text: &SourceText<'_>, raw: Vec<QuoteProposal>) -> Check<Vec<StructureQuote>> {
    if raw.is_empty() {
        return Err(Reason::InvalidShape);
    }
    if raw.len() > MAX_QUOTES {
        return Err(Reason::Limit);
    }
    raw.into_iter()
        .map(|proposal| {
            let quote = proposal.quote.replace("\r\n", "\n");
            if quote.trim().is_empty() || quote.len() > MAX_QUOTE_BYTES {
                return Err(Reason::InvalidShape);
            }
            if aura_secret_scanner::detect_text(&quote).is_some() {
                return Err(Reason::Credential);
            }
            let span = text.locate(proposal.field, &quote).ok_or(Reason::QuoteNotFound)?;
            Ok(StructureQuote { field: proposal.field, quote, span })
        })
        .collect()
}

fn interval(
    raw: Option<Value>,
    item: &str,
    field: &str,
    issues: &mut Issues,
) -> Option<OccurrenceInterval> {
    let parsed: Option<OccurrenceInterval> = decode(&raw?).ok();
    let valid = parsed.filter(|times| times.start <= times.end);
    if valid.is_none() {
        issues.add(&format!("{item}.{field}"), Reason::InvalidInterval);
    }
    valid
}

fn condition(text: &SourceText<'_>, raw: &Value) -> Check<StructuredCondition> {
    let item: ConditionProposal = decode(raw)?;
    Ok(StructuredCondition { label: hint(&item.label)?, evidence: quotes(text, item.evidence)? })
}

fn reserve(remaining: &mut usize, value: &impl Serialize) -> Check<()> {
    // Account for the second JSON quoting layer and the list separator.
    let json = serde_json::to_string(value).map_err(|_| Reason::InvalidShape)?;
    let encoded_bytes = serde_json::to_string(&json).map_err(|_| Reason::InvalidShape)?.len();
    *remaining = remaining.checked_sub(encoded_bytes).ok_or(Reason::Limit)?;
    Ok(())
}

pub(super) fn valid_parent(
    id: &str,
    parent: &str,
    references: &BTreeMap<String, Option<String>>,
) -> bool {
    let mut visited = BTreeSet::from([id]);
    let mut current = parent;
    while visited.insert(current) {
        match references.get(current) {
            Some(Some(next)) => current = next,
            Some(None) => return true,
            None => return false,
        }
    }
    false
}

pub(super) fn valid_engineering_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['/', '\\'])
        && (name.as_bytes().get(1) != Some(&b':') || name.as_bytes().get(2) == Some(&b':'))
        && !name.split(['/', '\\']).any(|part| part == "..")
}
