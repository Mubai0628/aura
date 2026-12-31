use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

use aura_context_domain::{
    CHARACTER_CLASS_ESTIMATOR_ID, CONTEXT_BUDGET_POLICY_V1, ContextBudgetError,
    ContextBudgetSnapshot, ContextItemEstimate, PROVIDER_MEASURED_ESTIMATOR_ID,
    TokenEstimateExactness, TokenEstimatorIdentity, UTF8_BYTE_UPPER_BOUND_ESTIMATOR_ID,
    request_input_budget_for_threshold, request_input_budget_v1, utf8_byte_upper_bound,
};

use crate::MeasuredRequest;
use aura_domain_common::{ContentHash, ProviderId};
use aura_model_domain::ModelAttachmentSnapshot;

/// An image's count when no estimator is registered for its model: the most an image costs
/// at the connected providers after they scale it (Anthropic about 1,600 tokens, OpenAI 1,105 for
/// a 1280x800 screenshot).
pub const IMAGE_UPPER_BOUND_TOKENS: u64 = 1_600;
pub const IMAGE_UPPER_BOUND_ESTIMATOR_ID: &str = "image_upper_bound_v1";
pub(crate) const REFERENCE_BPE_ESTIMATOR_ID: &str = "reference_bpe_v1";
pub(crate) const NATIVE_REASONING_ESTIMATOR_ID: &str = "native_reasoning_v1";

/// A local estimate for literal text with a multilingual reference vocabulary. No API protocol
/// or model name is used to select the vocabulary. Special-token spellings are ordinary text.
#[must_use]
pub fn reference_text_tokens(text: &str) -> u64 {
    static REFERENCE: OnceLock<Option<tiktoken_rs::CoreBPE>> = OnceLock::new();
    REFERENCE.get_or_init(|| tiktoken_rs::o200k_base().ok()).as_ref().map_or_else(
        || crate::character_class_tokens(text),
        |encoding| encoding.count_ordinary(text) as u64,
    )
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ModelEstimatorKey {
    pub provider_id: ProviderId,
    pub provider_model_name: String,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct MediaEstimatorKey {
    pub model: ModelEstimatorKey,
    pub media_type: String,
}

pub trait RegisteredExactTokenEstimator: Send + Sync {
    fn identity(&self) -> TokenEstimatorIdentity;
    fn estimate_canonical_text(&self, text: &str) -> Result<u64, ContextBudgetError>;
}

pub trait RegisteredNativeAttachmentEstimator: Send + Sync {
    fn identity(&self) -> TokenEstimatorIdentity;
    fn estimate_native_attachment(
        &self,
        attachment: &ModelAttachmentSnapshot,
    ) -> Result<u64, ContextBudgetError>;
}

#[derive(Clone, Debug)]
pub struct CanonicalTextBudgetItem {
    pub ordinal: u32,
    pub content_hash: ContentHash,
    pub canonical_text: String,
    pub kind: BudgetTextKind,
}

/// Whether bytes are read as literal text or replayed as provider-owned model state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BudgetTextKind {
    /// Text eligible for calibration when the same part was sent in a previous request.
    Text,
    /// A provider-owned record of the model's answer, with a separate estimate of the state.
    ProviderHistory { tokens: u64 },
    /// Serialized sources read as literal text in a separate request.
    Serialized,
}

/// An opaque continuation is not tokenized as ciphertext. When usage is unavailable, allow
/// roughly one token per eight bytes of opaque state, in addition to any exposed reasoning text.
pub(crate) fn estimate_native_reasoning(
    reported: Option<u64>,
    reasoning_text: &[&str],
    opaque_bytes: u64,
) -> BudgetTextKind {
    let tokens = reported.unwrap_or_else(|| {
        reasoning_text
            .iter()
            .map(|text| reference_text_tokens(text))
            .sum::<u64>()
            .saturating_add(opaque_bytes.div_ceil(8))
    });
    BudgetTextKind::ProviderHistory { tokens }
}

#[derive(Clone, Debug)]
pub struct NativeAttachmentBudgetItem {
    pub ordinal: u32,
    pub attachment: ModelAttachmentSnapshot,
}

#[derive(Default)]
pub struct ContextEstimatorRegistry {
    exact_text: BTreeMap<ModelEstimatorKey, Arc<dyn RegisteredExactTokenEstimator>>,
    native_media: BTreeMap<MediaEstimatorKey, Arc<dyn RegisteredNativeAttachmentEstimator>>,
    /// Parts no provider has counted go byte for byte instead of by character class.
    unmeasured_by_bytes: bool,
}

impl ContextEstimatorRegistry {
    /// Counts the parts no provider has counted byte for byte, a bound no tokenizer exceeds,
    /// instead of with the local reference vocabulary.
    #[must_use]
    pub fn counting_unmeasured_by_bytes(mut self) -> Self {
        self.unmeasured_by_bytes = true;
        self
    }

    pub fn register_exact_text(
        &mut self,
        key: ModelEstimatorKey,
        estimator: Arc<dyn RegisteredExactTokenEstimator>,
    ) -> Result<(), ContextBudgetError> {
        if estimator.identity().exactness != TokenEstimateExactness::Exact {
            return Err(ContextBudgetError::InvalidEstimatorIdentity);
        }
        self.exact_text.insert(key, estimator);
        Ok(())
    }

    pub fn register_native_media(
        &mut self,
        key: MediaEstimatorKey,
        estimator: Arc<dyn RegisteredNativeAttachmentEstimator>,
    ) -> Result<(), ContextBudgetError> {
        if estimator.identity().exactness != TokenEstimateExactness::Exact {
            return Err(ContextBudgetError::InvalidEstimatorIdentity);
        }
        self.native_media.insert(key, estimator);
        Ok(())
    }

    pub fn build_budget(
        &self,
        model: &ModelEstimatorKey,
        runtime_effective_window_tokens: u64,
        effective_max_output_tokens: u64,
        text_items: &[CanonicalTextBudgetItem],
        native_attachments: &[NativeAttachmentBudgetItem],
    ) -> Result<ContextBudgetSnapshot, ContextBudgetError> {
        let budget = self.estimate_budget(
            model,
            runtime_effective_window_tokens,
            effective_max_output_tokens,
            text_items,
            native_attachments,
        )?;
        if budget.estimated_input_tokens > budget.request_input_budget_tokens {
            return Err(ContextBudgetError::RequestBudgetExceeded);
        }
        Ok(budget)
    }

    pub fn estimate_budget(
        &self,
        model: &ModelEstimatorKey,
        runtime_effective_window_tokens: u64,
        effective_max_output_tokens: u64,
        text_items: &[CanonicalTextBudgetItem],
        native_attachments: &[NativeAttachmentBudgetItem],
    ) -> Result<ContextBudgetSnapshot, ContextBudgetError> {
        self.estimate_budget_measured(
            model,
            runtime_effective_window_tokens,
            effective_max_output_tokens,
            text_items,
            native_attachments,
            None,
        )
    }

    /// The same estimate, with the parts sent again counted at the rate the provider
    /// reported for the previous request of this model ([`MeasuredRequest`]).
    pub fn estimate_budget_measured(
        &self,
        model: &ModelEstimatorKey,
        runtime_effective_window_tokens: u64,
        effective_max_output_tokens: u64,
        text_items: &[CanonicalTextBudgetItem],
        native_attachments: &[NativeAttachmentBudgetItem],
        measured: Option<&MeasuredRequest>,
    ) -> Result<ContextBudgetSnapshot, ContextBudgetError> {
        self.estimate_budget_with_threshold(
            model,
            runtime_effective_window_tokens,
            effective_max_output_tokens,
            None,
            text_items,
            native_attachments,
            measured,
        )
    }

    /// Estimates the request budget; when `compaction_threshold_percent` is provided, the input
    /// budget is set directly to that percentage of the effective window (defaulting to 85%).
    #[allow(clippy::too_many_arguments)]
    pub fn estimate_budget_with_threshold(
        &self,
        model: &ModelEstimatorKey,
        runtime_effective_window_tokens: u64,
        effective_max_output_tokens: u64,
        compaction_threshold_percent: Option<u8>,
        text_items: &[CanonicalTextBudgetItem],
        native_attachments: &[NativeAttachmentBudgetItem],
        measured: Option<&MeasuredRequest>,
    ) -> Result<ContextBudgetSnapshot, ContextBudgetError> {
        validate_ordinals(text_items, native_attachments)?;
        let exact = self.exact_text.get(model);
        let mut item_estimates = Vec::with_capacity(text_items.len() + native_attachments.len());
        let mut estimated_input_tokens = 0_u64;

        for item in text_items {
            if item.content_hash != ContentHash::sha256(item.canonical_text.as_bytes()) {
                return Err(ContextBudgetError::ContentHashMismatch);
            }
            let byte_length = utf8_byte_upper_bound(&item.canonical_text);
            let counted = (item.kind == BudgetTextKind::Text)
                .then(|| measured?.sent_again(&item.content_hash, byte_length))
                .flatten();
            let (estimated_tokens, estimator) = match (item.kind, exact, counted) {
                (BudgetTextKind::ProviderHistory { tokens }, _, _) => (
                    tokens,
                    TokenEstimatorIdentity {
                        estimator_id: NATIVE_REASONING_ESTIMATOR_ID.to_owned(),
                        estimator_version: 1,
                        exactness: TokenEstimateExactness::Approximate,
                    },
                ),
                (_, Some(estimator), _) => {
                    (estimator.estimate_canonical_text(&item.canonical_text)?, estimator.identity())
                }
                (_, None, Some(tokens)) => (
                    tokens,
                    TokenEstimatorIdentity {
                        estimator_id: PROVIDER_MEASURED_ESTIMATOR_ID.to_owned(),
                        estimator_version: 2,
                        exactness: TokenEstimateExactness::Calibrated,
                    },
                ),
                (_, None, None) if self.unmeasured_by_bytes => (
                    byte_length,
                    TokenEstimatorIdentity {
                        estimator_id: UTF8_BYTE_UPPER_BOUND_ESTIMATOR_ID.to_owned(),
                        estimator_version: 1,
                        exactness: TokenEstimateExactness::UpperBound,
                    },
                ),
                (_, None, None) => (
                    reference_text_tokens(&item.canonical_text),
                    TokenEstimatorIdentity {
                        estimator_id: REFERENCE_BPE_ESTIMATOR_ID.to_owned(),
                        estimator_version: 1,
                        exactness: TokenEstimateExactness::Approximate,
                    },
                ),
            };
            estimated_input_tokens = estimated_input_tokens
                .checked_add(estimated_tokens)
                .ok_or(ContextBudgetError::ArithmeticOverflow)?;
            item_estimates.push(ContextItemEstimate {
                ordinal: item.ordinal,
                content_hash: item.content_hash.clone(),
                byte_length: u64::try_from(item.canonical_text.len())
                    .map_err(|_| ContextBudgetError::ArithmeticOverflow)?,
                estimated_tokens,
                estimator,
            });
        }

        for item in native_attachments {
            let key = MediaEstimatorKey {
                model: model.clone(),
                media_type: canonical_media_type(&item.attachment.media_type),
            };
            let (estimated_tokens, estimator) = match self.native_media.get(&key) {
                Some(estimator) => {
                    (estimator.estimate_native_attachment(&item.attachment)?, estimator.identity())
                }
                // An image no registered estimator counts is counted at what the connected
                // providers charge an image at most once they have scaled it.
                None if aura_model_domain::is_model_image(&key.media_type) => (
                    IMAGE_UPPER_BOUND_TOKENS,
                    TokenEstimatorIdentity {
                        estimator_id: IMAGE_UPPER_BOUND_ESTIMATOR_ID.to_owned(),
                        estimator_version: 1,
                        exactness: TokenEstimateExactness::UpperBound,
                    },
                ),
                None => return Err(ContextBudgetError::NativeAttachmentEstimatorMissing),
            };
            estimated_input_tokens = estimated_input_tokens
                .checked_add(estimated_tokens)
                .ok_or(ContextBudgetError::ArithmeticOverflow)?;
            item_estimates.push(ContextItemEstimate {
                ordinal: item.ordinal,
                content_hash: item.attachment.content_hash.clone(),
                byte_length: item.attachment.byte_length,
                estimated_tokens,
                estimator,
            });
        }
        item_estimates.sort_by_key(|item| item.ordinal);

        let (safety_reserve_tokens, request_input_budget_tokens) = if let Some(threshold_percent) =
            compaction_threshold_percent
        {
            request_input_budget_for_threshold(runtime_effective_window_tokens, threshold_percent)?
        } else {
            request_input_budget_v1(runtime_effective_window_tokens, effective_max_output_tokens)?
        };
        Ok(ContextBudgetSnapshot {
            policy: CONTEXT_BUDGET_POLICY_V1.to_owned(),
            runtime_effective_window_tokens,
            estimated_input_tokens,
            effective_max_output_tokens,
            output_reserve_tokens: effective_max_output_tokens,
            safety_reserve_tokens,
            request_input_budget_tokens,
            item_estimates,
        })
    }
}

fn validate_ordinals(
    text_items: &[CanonicalTextBudgetItem],
    native_attachments: &[NativeAttachmentBudgetItem],
) -> Result<(), ContextBudgetError> {
    let mut ordinals = text_items.iter().map(|item| item.ordinal).collect::<Vec<_>>();
    ordinals.extend(native_attachments.iter().map(|item| item.ordinal));
    ordinals.sort_unstable();
    if ordinals
        .iter()
        .enumerate()
        .all(|(index, ordinal)| u32::try_from(index + 1).is_ok_and(|expected| *ordinal == expected))
    {
        Ok(())
    } else {
        Err(ContextBudgetError::InvalidItemOrder)
    }
}

fn canonical_media_type(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

/// Returns `(tokens, bytes)` for text items in `budget`, excluding binary attachments and opaque
/// provider-history blocks whose byte lengths do not reflect text tokenization density.
///
/// Falls back to `(1, 1)` when no text estimates are present or when text tokens already meet or
/// exceed text bytes.
#[must_use]
pub fn text_token_rate(
    budget: &ContextBudgetSnapshot,
    attachments: &[ModelAttachmentSnapshot],
) -> (u64, u64) {
    let mut tokens = 0_u64;
    let mut bytes = 0_u64;
    for item in &budget.item_estimates {
        let id = item.estimator.estimator_id.as_str();
        if id == IMAGE_UPPER_BOUND_ESTIMATOR_ID || id == NATIVE_REASONING_ESTIMATOR_ID {
            continue;
        }
        let is_builtin_text = matches!(
            id,
            REFERENCE_BPE_ESTIMATOR_ID
                | PROVIDER_MEASURED_ESTIMATOR_ID
                | CHARACTER_CLASS_ESTIMATOR_ID
                | UTF8_BYTE_UPPER_BOUND_ESTIMATOR_ID
        );
        if !is_builtin_text
            && attachments.iter().any(|attachment| {
                attachment.content_hash == item.content_hash
                    && attachment.byte_length == item.byte_length
            })
        {
            continue;
        }
        tokens = tokens.saturating_add(item.estimated_tokens);
        bytes = bytes.saturating_add(item.byte_length);
    }
    if tokens == 0 || bytes == 0 || tokens >= bytes { (1, 1) } else { (tokens, bytes) }
}

#[cfg(test)]
#[path = "estimator_regressions.rs"]
mod regressions;

#[cfg(test)]
mod tests {
    use aura_domain_common::{ArtifactId, EventId};
    use aura_model_domain::ModelAttachmentSnapshot;

    use super::*;

    struct Exact;

    impl RegisteredExactTokenEstimator for Exact {
        fn identity(&self) -> TokenEstimatorIdentity {
            TokenEstimatorIdentity {
                estimator_id: "fixture_exact".to_owned(),
                estimator_version: 3,
                exactness: TokenEstimateExactness::Exact,
            }
        }

        fn estimate_canonical_text(&self, text: &str) -> Result<u64, ContextBudgetError> {
            u64::try_from(text.chars().count()).map_err(|_| ContextBudgetError::ArithmeticOverflow)
        }
    }

    struct Native;

    impl RegisteredNativeAttachmentEstimator for Native {
        fn identity(&self) -> TokenEstimatorIdentity {
            TokenEstimatorIdentity {
                estimator_id: "fixture_media_exact".to_owned(),
                estimator_version: 1,
                exactness: TokenEstimateExactness::Exact,
            }
        }

        fn estimate_native_attachment(
            &self,
            _attachment: &ModelAttachmentSnapshot,
        ) -> Result<u64, ContextBudgetError> {
            Ok(97)
        }
    }

    fn key() -> ModelEstimatorKey {
        ModelEstimatorKey {
            provider_id: ProviderId::new(),
            provider_model_name: "fixture-model".to_owned(),
        }
    }

    fn text(ordinal: u32, value: &str) -> CanonicalTextBudgetItem {
        CanonicalTextBudgetItem {
            ordinal,
            content_hash: ContentHash::sha256(value.as_bytes()),
            canonical_text: value.to_owned(),
            kind: BudgetTextKind::Text,
        }
    }

    fn attachment(ordinal: u32) -> NativeAttachmentBudgetItem {
        NativeAttachmentBudgetItem {
            ordinal,
            attachment: ModelAttachmentSnapshot {
                source_event_id: EventId::new(),
                artifact_id: ArtifactId::new(),
                file_reference_id: None,
                display_name: "image.png".to_owned(),
                media_type: "image/png".to_owned(),
                byte_length: 32,
                content_hash: ContentHash::sha256(&[0; 32]),
            },
        }
    }

    #[test]
    fn reference_count_keeps_v1_reserve_and_the_explicit_byte_bound() {
        let budget = ContextEstimatorRegistry::default()
            .build_budget(&key(), 32_768, 1_024, &[text(1, "你好, world")], &[])
            .expect("budget");
        assert_eq!(budget.estimated_input_tokens, reference_text_tokens("你好, world"));
        assert_eq!(budget.safety_reserve_tokens, 4_096);
        let estimator = &budget.item_estimates[0].estimator;
        assert_eq!(estimator.estimator_id, REFERENCE_BPE_ESTIMATOR_ID);
        assert_eq!(estimator.exactness, TokenEstimateExactness::Approximate);
        let bytes = ContextEstimatorRegistry::default()
            .counting_unmeasured_by_bytes()
            .build_budget(&key(), 32_768, 1_024, &[text(1, "你好")], &[])
            .expect("budget");
        assert_eq!(bytes.estimated_input_tokens, 6);
        assert_eq!(bytes.item_estimates[0].estimator.exactness, TokenEstimateExactness::UpperBound);
    }

    #[test]
    fn calibration_carries_recurring_text_and_leaves_serialized_sources_literal() {
        let model = key();
        let estimators = ContextEstimatorRegistry::default();
        let repeated = "Choose the best answer and explain it.\n".repeat(1_000);
        let previous = estimators
            .build_budget(&model, 256_000, 4_096, &[text(1, &repeated)], &[])
            .expect("first request");
        let reported = previous.estimated_input_tokens + 800;
        let measured = MeasuredRequest::from_report(reported, 0, &previous.item_estimates)
            .expect("comparable prior request");

        let serialized =
            CanonicalTextBudgetItem { kind: BudgetTextKind::Serialized, ..text(2, &repeated) };
        let current = estimators
            .estimate_budget_measured(
                &model,
                256_000,
                4_096,
                &[text(1, &repeated), serialized, text(3, "新请求")],
                &[],
                Some(&measured),
            )
            .expect("budget");
        assert_eq!(current.item_estimates[0].estimated_tokens, reported);
        assert_eq!(current.item_estimates[1].estimated_tokens, previous.estimated_input_tokens);
        assert_eq!(current.item_estimates[2].estimated_tokens, reference_text_tokens("新请求"));
    }

    #[test]
    fn registered_exact_estimator_does_not_reduce_safety_reserve() {
        let model = key();
        let mut registry = ContextEstimatorRegistry::default();
        registry.register_exact_text(model.clone(), Arc::new(Exact)).expect("register");
        let budget =
            registry.build_budget(&model, 256_000, 4_096, &[text(1, "你好")], &[]).expect("budget");
        assert_eq!(budget.estimated_input_tokens, 2);
        assert_eq!(budget.safety_reserve_tokens, 12_800);
        assert_eq!(budget.item_estimates[0].estimator.estimator_version, 3);
    }

    #[test]
    fn native_media_fails_closed_until_provider_model_media_estimator_is_registered() {
        let model = key();
        let mut registry = ContextEstimatorRegistry::default();
        let mut pdf = attachment(1);
        pdf.attachment.media_type = "application/pdf".to_owned();
        assert_eq!(
            registry.build_budget(&model, 32_768, 1_024, &[], &[pdf]),
            Err(ContextBudgetError::NativeAttachmentEstimatorMissing)
        );
        // An image is counted at the most an image costs until its model's estimator is
        // registered.
        let bound =
            registry.build_budget(&model, 32_768, 1_024, &[], &[attachment(1)]).expect("budget");
        assert_eq!(bound.estimated_input_tokens, IMAGE_UPPER_BOUND_TOKENS);
        assert_eq!(bound.item_estimates[0].estimator.exactness, TokenEstimateExactness::UpperBound);
        registry
            .register_native_media(
                MediaEstimatorKey { model: model.clone(), media_type: "image/png".to_owned() },
                Arc::new(Native),
            )
            .expect("register");
        let budget =
            registry.build_budget(&model, 32_768, 1_024, &[], &[attachment(1)]).expect("budget");
        assert_eq!(budget.estimated_input_tokens, 97);
        assert_eq!(budget.item_estimates[0].estimator.estimator_id, "fixture_media_exact");
    }

    #[test]
    fn text_token_rate_excludes_binary_attachments_and_opaque_reasoning() {
        let mut registry = ContextEstimatorRegistry::default();
        let model = ModelEstimatorKey {
            provider_id: aura_domain_common::ProviderId::new(),
            provider_model_name: "vision-model".to_owned(),
        };
        registry
            .register_native_media(
                MediaEstimatorKey { model: model.clone(), media_type: "image/webp".to_owned() },
                Arc::new(Native),
            )
            .expect("register media estimator");
        let text = "hello world ".repeat(1_000);
        let custom_att = ModelAttachmentSnapshot {
            source_event_id: EventId::new(),
            artifact_id: ArtifactId::new(),
            file_reference_id: None,
            display_name: "photo.webp".to_owned(),
            media_type: "image/webp".to_owned(),
            byte_length: 2_000_000,
            content_hash: ContentHash::sha256(b"custom-webp"),
        };
        let default_att = ModelAttachmentSnapshot {
            source_event_id: EventId::new(),
            artifact_id: ArtifactId::new(),
            file_reference_id: None,
            display_name: "frame.png".to_owned(),
            media_type: "image/png".to_owned(),
            byte_length: 5_000_000,
            content_hash: ContentHash::sha256(b"default-png"),
        };
        let budget = registry
            .estimate_budget(
                &model,
                200_000,
                8_192,
                &[
                    CanonicalTextBudgetItem {
                        ordinal: 1,
                        content_hash: ContentHash::sha256(text.as_bytes()),
                        canonical_text: text.clone(),
                        kind: BudgetTextKind::Text,
                    },
                    CanonicalTextBudgetItem {
                        ordinal: 2,
                        content_hash: ContentHash::sha256(b"opaque-blob"),
                        canonical_text: "opaque-blob".to_owned(),
                        kind: BudgetTextKind::ProviderHistory { tokens: 500 },
                    },
                ],
                &[
                    NativeAttachmentBudgetItem { ordinal: 3, attachment: custom_att.clone() },
                    NativeAttachmentBudgetItem { ordinal: 4, attachment: default_att.clone() },
                ],
            )
            .expect("budget");
        let (rate_tokens, rate_bytes) =
            text_token_rate(&budget, &[custom_att.clone(), default_att]);
        assert_eq!(rate_bytes, text.len() as u64);
        assert_eq!(rate_tokens, reference_text_tokens(&text));

        // Without text estimates, fall back cleanly to 1:1.
        let image_only = registry
            .estimate_budget(
                &model,
                200_000,
                8_192,
                &[],
                &[NativeAttachmentBudgetItem { ordinal: 1, attachment: custom_att.clone() }],
            )
            .expect("image-only budget");
        assert_eq!(text_token_rate(&image_only, &[custom_att]), (1, 1));
    }
}
