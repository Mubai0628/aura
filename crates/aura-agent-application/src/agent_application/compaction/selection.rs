use super::*;

/// Compaction is driven strictly by the model's configured compaction threshold (default 85%).
/// Requests at or below the threshold go directly to the model without preemptive compaction.
pub(in crate::agent_application) fn should_compact_before_growth(
    context: &ContextProjectionSnapshot,
    _output_limit: u64,
    _summary_target: u64,
    _has_addition: bool,
    _previous_tool_request: Option<&ContextProjectionSnapshot>,
) -> bool {
    let budget = &context.budget;
    budget.estimated_input_tokens > budget.request_input_budget_tokens
}

use std::collections::BTreeSet;
pub(super) struct Sources {
    pub record: store::Compaction,
    pub content: String,
}

pub(super) struct AdoptedHistory {
    pub cutoff: SessionSequence,
    pub events: BTreeSet<EventId>,
    pub items_for_read_gap: Option<Vec<LogicalConversationItem>>,
}

/// The text token-to-byte rate the request's own estimate uses for text parts, excluding binary
/// attachments and opaque provider-history blocks. History units are measured in JSON text bytes,
/// so they are planned at the text rate of the budget they are planned against.
fn planning_rate(
    budget: &ContextBudgetSnapshot,
    attachments: &[aura_model_domain::ModelAttachmentSnapshot],
) -> (u64, u64) {
    aura_context_runtime::text_token_rate(budget, attachments)
}
pub(in crate::agent_application) fn event_id(item: &LogicalConversationItem) -> EventId {
    match item {
        LogicalConversationItem::User { source_event_id, .. }
        | LogicalConversationItem::Assistant { source_event_id, .. }
        | LogicalConversationItem::ToolResult { source_event_id, .. } => *source_event_id,
    }
}

struct RetentionBudget {
    window: u64,
    input_limit: u64,
    hard_limit: u64,
    fixed: u64,
    automatic_reserve: Option<u64>,
}

impl RetentionBudget {
    fn plan(
        &self,
        units: &mut Vec<HistoryEventUnit>,
        members: &mut Vec<Vec<EventId>>,
        boundary: Option<&BTreeSet<EventId>>,
    ) -> anyhow::Result<Option<RecentHistoryPlan>> {
        let mut outside = 0_u64;
        if let Some(events) = boundary {
            // New arrivals cannot be sent on the older prefix. They still occupy space in
            // the next live request, including every member of a partially admitted group.
            (*units, *members) = std::mem::take(units)
                .into_iter()
                .zip(std::mem::take(members))
                .filter(|(unit, ids)| {
                    let covered = ids.iter().all(|id| events.contains(id));
                    if !covered {
                        outside = outside.saturating_add(unit.estimated_tokens);
                    }
                    covered
                })
                .unzip();
        }
        // Do not try to make a request fit by summarizing its unsealed groups.
        let unsealed = units.iter().filter(|u| !u.sealed).map(|u| u.estimated_tokens).sum::<u64>();
        if self.automatic_reserve.is_some() && self.fixed.saturating_add(unsealed) > self.hard_limit
        {
            return Ok(None);
        }
        // The summary goal is an estimate. Charge it to discretionary retention only:
        // a short summary may still fit, and an explicit manual summary keeps its policy.
        let reserved = self.automatic_reserve.map_or(0, |goal| outside.saturating_add(goal));
        Ok(Some(plan_recent_history(
            self.window,
            self.input_limit,
            self.fixed.saturating_add(reserved),
            units,
        )?))
    }
}

/// Chooses which history units this compaction may replace.
///
/// The history scan, event lookup and sequence allocation share one journal lock on the
/// bounded Agent Store owner.
pub(super) async fn select(
    app: Arc<AgentApplication>,
    input: Arc<ContextPreparationInput>,
    non_history_tokens: u64,
    budget: ContextBudgetSnapshot,
    summary_target: Option<u64>,
    admitted: Option<AdoptedHistory>,
    must_cover: BTreeSet<EventId>,
) -> anyhow::Result<Option<Sources>> {
    let run_id = input.request.agent_run_id;
    let store = Arc::clone(&app.store);
    store
        .read_snapshot(
            StoreStep::run(run_id, "agent.context.compaction_select"),
            move |db| {
    let run = aura_persistence_v2::agent::turns::load_run(db, input.request.agent_run_id)?;
    let turn = aura_persistence_v2::agent::turns::load(db, run.turn_task_id)?;
    let groups = aura_persistence_v2::context::history(db, input.request.session_id)?;
    let previous = input.inspector.compaction.source_context_snapshot_id
        .map(|id| store::load(db, id)).transpose()?;
    // History a branch carried keeps its place from the conversation it came from, which
    // may no longer exist to ask.
    let carried =
        aura_persistence_v2::agent::branch::history_sequences(db, input.request.session_id)?;
    let cutoff = admitted.as_ref().map_or(input.request.history_cutoff, |history| history.cutoff);
    let frozen = admitted.as_ref().and_then(|history| history.items_for_read_gap.as_ref());
    let history = frozen.unwrap_or(&input.recent_history_items);
    let mut units = vec![];
    let mut members: Vec<Vec<EventId>> = vec![];
    let (rate_tokens, rate_bytes) = planning_rate(&budget, &input.attachments);
    let mut index = 0;
    while index < history.len() {
        let item = &history[index];
        let event = event_id(item);
        let group = groups.iter().find(|g| g.assistant_response_event_id == event);
        let count = match item {
            LogicalConversationItem::Assistant { tool_calls, .. } => 1 + tool_calls.len(),
            _ => 1,
        };
        anyhow::ensure!(
            index + count <= history.len(),
            "context.compaction_incomplete_group"
        );
        let values = &history[index..index + count];
        if let LogicalConversationItem::Assistant { tool_calls, .. } = item {
            for (call, result) in tool_calls.iter().zip(&values[1..]) {
                anyhow::ensure!(
                    matches!(result,LogicalConversationItem::ToolResult{tool_call_id,..} if *tool_call_id==call.tool_call_id),
                    "context.compaction_tool_pair"
                );
            }
            anyhow::ensure!(
                tool_calls.is_empty() || group.is_some(),
                "context.compaction_unsealed_group"
            );
        } else {
            anyhow::ensure!(
                !matches!(item, LogicalConversationItem::ToolResult { .. }),
                "context.compaction_orphan_result"
            );
        }
        let sequence: i64 = match carried.get(&event) {
            Some(sequence) => i64::try_from(*sequence)?,
            None => db.query_row(
                "SELECT sequence FROM events WHERE event_id=?1",
                [event.to_string()],
                |r| r.get(0),
            )?,
        };
        // A sealed assistant + all tool results is one indivisible planner unit.
        // Root user and latest continuation remain verbatim protocol facts.
        let sealed = event != turn.root_user_event_id
            && (index + count < history.len() || frozen.is_some());
        let unit_bytes = serde_json::to_vec(values)?.len() as u64;
        units.push(HistoryEventUnit {
            event_id: event,
            sequence: SessionSequence::new(sequence.try_into()?),
            turn_segment_id: turn.turn_task_id.to_string(),
            history_atomic_group_ref: group.map(|g| g.group_ref()).transpose()?,
            atomic_group_id: None,
            kind: if matches!(item, LogicalConversationItem::User { .. }) {
                HistoryEventKind::UserMessage
            } else {
                HistoryEventKind::AssistantMessage
            },
            estimated_tokens: unit_bytes.saturating_mul(rate_tokens).div_ceil(rate_bytes),
            sealed,
        });
        members.push(values.iter().map(event_id).collect::<Vec<_>>());
        index += count;
    }
    // The latest assistant/tool group is the continuation this request still
    // has to validate. A trailing addition is its own unsealed unit and must
    // not make that group eligible to compact.
    if frozen.is_none() {
        retain_current_continuation(&mut units);
    }
    // With a read gap the planner scans the frozen prefix itself, so the live arrivals
    // are absent from the group list. Reserve their cost once without expanding the prefix.
    let mut automatic_reserve = summary_target;
    if let (Some(reserve), Some(prefix)) = (&mut automatic_reserve, frozen) {
        let previous_ids = prefix.iter().map(event_id).collect::<BTreeSet<_>>();
        for item in input.recent_history_items.iter().filter(|i| !previous_ids.contains(&event_id(i))) {
            let bytes = serde_json::to_vec(item)?.len() as u64;
            *reserve = reserve.saturating_add(bytes.saturating_mul(rate_tokens).div_ceil(rate_bytes));
        }
    }
    let retention = RetentionBudget {
        window: input.request.runtime_effective_window_tokens,
        input_limit: budget.request_input_budget_tokens,
        hard_limit: aura_context_domain::hard_window_input_limit(
            input.request.runtime_effective_window_tokens,
            input.request.output_request.effective_max_output_tokens,
        ),
        fixed: non_history_tokens,
        automatic_reserve,
    };
    let boundary = admitted.as_ref().filter(|_| frozen.is_none()).map(|b| &b.events);
    let Some(plan) = retention.plan(&mut units, &mut members, boundary)? else {
        return Ok(None);
    };
    let earlier = previous.as_ref().and_then(|p| p.result.as_ref()).map(super::summary::text);
    let mut taken: BTreeSet<_> = plan.compact_event_ids.iter().copied().collect();
    taken.extend(units.iter().zip(&members).filter_map(|(unit, ids)| {
        (unit.sealed && ids.iter().any(|id| must_cover.contains(id))).then_some(unit.event_id)
    }));
    let selected = units
        .iter()
        .zip(&members)
        .filter(|(u, _)| taken.contains(&u.event_id))
        .flat_map(|(_, m)| m.iter().copied())
        .collect::<BTreeSet<_>>();
    if selected.is_empty() || !must_cover.is_subset(&selected) {
        return Ok(None);
    }
    // Core keeps every source it replaces; the model is given the earlier summary and the
    // history itself.
    let mut drafts = vec![];
    let mut contents = vec![];
    for item in history {
        if selected.contains(&event_id(item)) {
            let source_ref = ContextSourceRef::Event { event_id: event_id(item) };
            let content = serde_json::to_string(item)?;
            drafts.push(CompactionSourceDraft {
                kind: CompactionAnchorKind::Event,
                source_ref: source_ref.clone(),
                source_hash: conversation_item_anchor_hash(item)?,
                preview: content.chars().take(128).collect(),
            });
            contents.push(serde_json::to_value(item)?);
        }
    }
    if let Some(p) = &previous {
        let id = p
            .result_artifact_id
            .ok_or_else(|| anyhow::anyhow!("context.compaction_artifact_missing"))?;
        drafts.push(CompactionSourceDraft {
            kind: CompactionAnchorKind::Artifact,
            source_ref: ContextSourceRef::Artifact { artifact_id: id },
            source_hash: compaction_result_anchor_hash(
                p.result
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("context.compaction_result_missing"))?,
            )?,
            preview: "Previous verified compaction; follow its anchors to original sources".into(),
        });
    }
    let anchors = build_anchor_manifest(drafts)?;
    let source_span = CompactionSourceSpan {
        start_sequence: units
            .iter()
            .filter(|u| taken.contains(&u.event_id))
            .map(|u| u.sequence)
            .min()
            .ok_or_else(|| anyhow::anyhow!("context.compaction_empty"))?,
        end_sequence: cutoff,
        source_refs: anchors.anchors.iter().map(|a| a.source_ref.clone()).collect(),
    };
    let background_sources = super::dependencies::collect(&input, previous.as_ref())?;
    let mut excluded =
        previous.map_or_else(BTreeSet::new, |p| p.excluded_event_ids.into_iter().collect());
    excluded.extend(selected);
    let content = serde_json::to_string(
        &serde_json::json!({"earlier_summary": earlier, "history": contents}),
    )?;
    let record = store::Compaction {
        id: ContextProjectionSnapshotId::new(),
        session_id: input.request.session_id,
        agent_run_id: input.request.agent_run_id,
        source_step_id: input.request.model_step_id,
        sequence: store::next_sequence(db, input.request.session_id)?,
        revision: Revision::INITIAL,
        state: "running".into(),
        source_span,
        anchors,
        source_artifact_id: ArtifactId::new(),
        source_hash: ContentHash::sha256(content.as_bytes()),
        excluded_event_ids: excluded.into_iter().collect(),
        background_sources,
        retained_recent_tokens: plan.retained_recent_tokens,
        retention_exceptions: plan.retention_exceptions,
        attempts: vec![],
        result: None,
        result_artifact_id: None,
        created_at: UtcTimestamp::now(),
    };
    Ok(Some(Sources { record, content }))
            },
        )
        .await
}

pub(super) fn retain_current_continuation(units: &mut [HistoryEventUnit]) {
    if let Some(index) =
        units.iter().rposition(|unit| unit.kind == HistoryEventKind::AssistantMessage)
    {
        units[index].sealed = false;
    }
}

#[cfg(test)]
fn continuation_unit(
    sequence: u64,
    kind: HistoryEventKind,
    tokens: u64,
    sealed: bool,
) -> HistoryEventUnit {
    HistoryEventUnit {
        event_id: EventId::new(),
        sequence: SessionSequence::new(sequence),
        turn_segment_id: "segment".to_owned(),
        history_atomic_group_ref: None,
        atomic_group_id: None,
        kind,
        estimated_tokens: tokens,
        sealed,
    }
}

#[cfg(test)]
#[test]
fn a_trailing_addition_keeps_the_current_assistant_group() {
    let root = continuation_unit(1, HistoryEventKind::UserMessage, 10, false);
    let earlier = continuation_unit(2, HistoryEventKind::UserMessage, 100, true);
    let assistant = continuation_unit(3, HistoryEventKind::AssistantMessage, 100, true);
    let addition = continuation_unit(4, HistoryEventKind::UserMessage, 10, false);
    let mut units = vec![root.clone(), earlier.clone(), assistant.clone(), addition.clone()];
    retain_current_continuation(&mut units);
    assert!(!units[2].sealed, "the current assistant/tool group stays");
    assert!(units[1].sealed, "an earlier sealed unit can still compact");
    let plan = plan_recent_history(100, 100, 0, &units).expect("plan");
    assert!(plan.compact_event_ids.contains(&earlier.event_id));
    assert!(!plan.compact_event_ids.contains(&assistant.event_id));
    assert!(!plan.compact_event_ids.contains(&addition.event_id));
    assert!(!plan.compact_event_ids.contains(&root.event_id));
}

#[cfg(test)]
mod retention_tests {
    use super::*;

    #[test]
    fn newest_tool_group_outside_the_summary_prefix_still_needs_room() {
        let budget = RetentionBudget {
            window: 96_000,
            input_limit: 57_532,
            hard_limit: 57_532,
            fixed: 27_627,
            automatic_reserve: Some(3_000),
        };
        let mut units = vec![
            continuation_unit(1, HistoryEventKind::UserMessage, 100, false),
            continuation_unit(2, HistoryEventKind::AssistantMessage, 12_000, true),
            continuation_unit(3, HistoryEventKind::AssistantMessage, 9_534, true),
            continuation_unit(4, HistoryEventKind::AssistantMessage, 8_160, false),
        ];
        let arriving = units[3].event_id;
        let mut members = units.iter().map(|u| vec![u.event_id]).collect::<Vec<_>>();
        let prefix = members.iter().flatten().copied().collect();
        // The newly arrived tool result is not in the admitted request.
        let result = EventId::new();
        members[3].push(result);
        let plan = budget
            .plan(&mut units, &mut members, Some(&prefix))
            .expect("compute retention")
            .expect("eligible prefix");
        assert!(!plan.compact_event_ids.contains(&arriving));
        assert!(!members.iter().flatten().any(|id| *id == result));
        assert!(
            budget.fixed + 100 + 8_160 + 3_000 + plan.retained_recent_tokens
                <= budget.input_limit / 4 * 3,
            "live history would fill the next request: {plan:?}"
        );
        assert_eq!(plan.compact_event_ids.len(), 2);
    }

    #[test]
    fn a_tight_request_reserves_the_new_summary_without_changing_manual_retention() {
        let mut units = vec![
            continuation_unit(1, HistoryEventKind::AssistantMessage, 9_500, true),
            continuation_unit(2, HistoryEventKind::AssistantMessage, 500, false),
        ];
        let mut members = units.iter().map(|u| vec![u.event_id]).collect::<Vec<_>>();
        let mut budget = RetentionBudget {
            window: 96_000,
            input_limit: 55_036,
            hard_limit: 55_036,
            fixed: 28_597,
            automatic_reserve: None,
        };
        let manual = budget
            .plan(&mut units, &mut members, None)
            .expect("compute manual retention")
            .expect("manual plan");
        assert_eq!(manual.retained_recent_tokens, 9_500);
        budget.automatic_reserve = Some(3_000);
        let tight = budget
            .plan(&mut units, &mut members, None)
            .expect("compute tight retention")
            .expect("tight plan");
        assert_eq!(tight.compact_event_ids, vec![units[0].event_id]);
        assert_eq!(tight.retained_event_ids, vec![units[1].event_id]);
        budget.input_limit = 59_200;
        let spacious = budget
            .plan(&mut units, &mut members, None)
            .expect("compute spacious retention")
            .expect("spacious plan");
        assert_eq!(spacious, manual);
    }

    #[test]
    fn summary_estimate_never_blocks_eligible_history_or_splits_the_continuation() {
        let mut units = vec![
            continuation_unit(1, HistoryEventKind::UserMessage, 2_500, true),
            continuation_unit(2, HistoryEventKind::AssistantMessage, 4_000, false),
        ];
        let mut members = units.iter().map(|u| vec![u.event_id]).collect::<Vec<_>>();
        let mut budget = RetentionBudget {
            window: 96_000,
            input_limit: 59_200,
            hard_limit: 59_200,
            fixed: 54_000,
            automatic_reserve: Some(3_000),
        };
        let tight = budget
            .plan(&mut units, &mut members, None)
            .expect("compute tight retention")
            .expect("eligible history");
        assert_eq!(tight.compact_event_ids, vec![units[0].event_id]);
        assert_eq!(tight.retained_event_ids, vec![units[1].event_id]);
        budget.hard_limit = 91_904;
        budget.fixed = 55_201;
        let above_threshold_within_hard_limit = budget
            .plan(&mut units, &mut members, None)
            .expect("compute compaction between threshold and hard limit")
            .expect("sealed history still compacts down to zero retained sealed rounds");
        assert_eq!(above_threshold_within_hard_limit.compact_event_ids, vec![units[0].event_id]);
        budget.hard_limit = budget.input_limit;
        assert!(
            budget
                .plan(&mut units, &mut members, None)
                .expect("compute continuation retention")
                .is_none()
        );
    }
}

#[cfg(test)]
#[test]
fn compaction_triggers_only_when_input_exceeds_configured_threshold() {
    let mut current = aura_context_fixtures::p06_prepared_context_fixture()
        .expect("fixture")
        .prepared
        .context
        .snapshot;
    current.budget.runtime_effective_window_tokens = 100_000;
    current.budget.safety_reserve_tokens = 0;
    current.budget.request_input_budget_tokens = 85_000;

    current.budget.estimated_input_tokens = 84_999;
    assert!(!should_compact_before_growth(&current, 64_000, 3_000, false, None));
    assert!(!should_compact_before_growth(&current, 64_000, 3_000, true, None));

    current.budget.estimated_input_tokens = 85_000;
    assert!(!should_compact_before_growth(&current, 64_000, 3_000, false, None));

    current.budget.estimated_input_tokens = 85_001;
    assert!(should_compact_before_growth(&current, 64_000, 3_000, false, None));
}

#[cfg(test)]
#[test]
fn image_and_opaque_bytes_do_not_dilute_compaction_planning_rate() {
    use aura_context_domain::{
        CONTEXT_BUDGET_POLICY_V1, ContextItemEstimate, PROVIDER_MEASURED_ESTIMATOR_ID,
        TokenEstimateExactness, TokenEstimatorIdentity,
    };
    use aura_context_runtime::IMAGE_UPPER_BOUND_ESTIMATOR_ID;

    let item = |ordinal: u32, byte_length: u64, estimated_tokens: u64, id: &str, exactness| {
        ContextItemEstimate {
            ordinal,
            content_hash: ContentHash::sha256(&ordinal.to_le_bytes()),
            byte_length,
            estimated_tokens,
            estimator: TokenEstimatorIdentity {
                estimator_id: id.to_owned(),
                estimator_version: 2,
                exactness,
            },
        }
    };
    let mut estimates = vec![
        item(
            1,
            921_633,
            316_025,
            PROVIDER_MEASURED_ESTIMATOR_ID,
            TokenEstimateExactness::Calibrated,
        ),
        item(2, 25_203, 8_782, "reference_bpe_v1", TokenEstimateExactness::Approximate),
        // Opaque native reasoning ciphertext also has far lower token-per-byte density than text.
        item(3, 3_924_258, 145_797, "native_reasoning_v1", TokenEstimateExactness::Approximate),
    ];
    for idx in 0..9_u32 {
        estimates.push(item(
            4 + idx,
            1_366_632,
            1_600,
            IMAGE_UPPER_BOUND_ESTIMATOR_ID,
            TokenEstimateExactness::UpperBound,
        ));
    }
    let estimated_input_tokens = estimates.iter().map(|e| e.estimated_tokens).sum::<u64>();
    let budget = ContextBudgetSnapshot {
        policy: CONTEXT_BUDGET_POLICY_V1.to_owned(),
        runtime_effective_window_tokens: 540_000,
        estimated_input_tokens,
        effective_max_output_tokens: 32_000,
        output_reserve_tokens: 32_000,
        safety_reserve_tokens: 27_000,
        request_input_budget_tokens: 481_000,
        item_estimates: estimates,
    };

    let (rate_tokens, rate_bytes) = planning_rate(&budget, &[]);
    assert_eq!(rate_tokens, 316_025 + 8_782, "only text tokens should set the text planning rate");
    assert_eq!(rate_bytes, 921_633 + 25_203, "image and opaque bytes must not dilute the rate");

    // With 260K real tokens of sealed text history (~758 KB) on a 540K window, the planner must
    // compact most of it and keep ~8%–10% (~43K–54K tokens) rather than undercounting by >10x.
    let unit_bytes = 38_000_u64;
    let unit_tokens = unit_bytes.saturating_mul(rate_tokens).div_ceil(rate_bytes);
    let units: Vec<_> = (1..=20)
        .map(|seq| {
            continuation_unit(seq, HistoryEventKind::AssistantMessage, unit_tokens, seq < 20)
        })
        .collect();
    let plan = plan_recent_history(540_000, 481_000, 60_000, &units).expect("plan");
    assert!(
        plan.compact_event_ids.len() >= 14,
        "expected >= 14 of 19 sealed groups compacted, got {} (unit_tokens={unit_tokens})",
        plan.compact_event_ids.len()
    );
    assert!(
        plan.retained_recent_tokens <= 54_000,
        "retained recent tokens should stay within 10% cap, got {}",
        plan.retained_recent_tokens
    );
}
