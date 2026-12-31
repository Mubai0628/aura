//! Detects raw internal tool-call protocol markup (such as DeepSeek DSML tags) leaked into plain
//! assistant text when an upstream gateway fails to parse a model's tool invocation.
//!
//! When tools are exposed on the current request, raw `<｜DSML｜ invoke ...>` or legacy
//! `<｜tool▁call...` markers appearing outside Markdown code blocks and inline code spans end the
//! attempt before any output or partial tool batch is committed, so the agent loop can ask the
//! step again with a cache-preserving retry note instead of showing raw markup or ending the turn
//! prematurely.
use aura_domain_common::ModelContentBlockId;
use aura_model_domain::{ModelStreamEvent, NormalizedModelOutput};

/// Failure code recorded when assistant text leaks raw tool-call protocol markup.
pub const LEAKED_TOOL_MARKUP: &str = "model_leaked_tool_markup";

/// Maximum candidate bytes held while checking whether a trailing `<` starts a leaked tag.
const MAX_CANDIDATE_BYTES: usize = 48;

const DSML_KEYWORDS: [&str; 4] = ["invoke", "function_calls", "calls", "parameter"];
const LEGACY_TOOL_PREFIX: &str = "<\u{FF5C}tool\u{2581}call";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CandidateMatch {
    Complete,
    Prefix,
    Mismatch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LineFenceState {
    LeadingSpaces(u8),
    FenceChars { ch: char, count: usize },
    FenceInfo { ch: char, count: usize, invalid_backtick: bool },
    ClosingSpaces { ch: char, count: usize },
    Other,
}

/// Streaming guard that filters `AssistantTextDelta` chunks and detects leaked protocol markup
/// before those markers can reach visible stream projections.
pub(crate) struct LeakedToolMarkupGuard {
    enabled: bool,
    detected: bool,
    in_fence: Option<(char, usize)>,
    in_inline_ticks: usize,
    inline_run: usize,
    line_state: LineFenceState,
    line_had_content: bool,
    held_block: Option<ModelContentBlockId>,
    candidate: String,
}

impl LeakedToolMarkupGuard {
    #[must_use]
    pub(crate) fn new(tools_exposed: bool) -> Self {
        Self {
            enabled: tools_exposed,
            detected: false,
            in_fence: None,
            in_inline_ticks: 0,
            inline_run: 0,
            line_state: LineFenceState::LeadingSpaces(0),
            line_had_content: false,
            held_block: None,
            candidate: String::new(),
        }
    }

    /// Filters one decoded batch. Returns the safe events to emit and whether leaked markup was
    /// detected (in which case the caller aborts the attempt without emitting the leaked marker).
    pub(crate) fn filter(
        &mut self,
        events: Vec<ModelStreamEvent>,
    ) -> (Vec<ModelStreamEvent>, bool) {
        if !self.enabled {
            return (events, false);
        }
        if self.detected {
            return (Vec::new(), true);
        }
        let mut out = Vec::with_capacity(events.len());
        for event in events {
            match event {
                ModelStreamEvent::AssistantTextDelta { block_id, text } => {
                    if let Some(prev) = self.held_block
                        && prev != block_id
                    {
                        self.flush_candidate(&mut out);
                    }
                    let mut safe = String::new();
                    if self.feed_text(block_id, &text, &mut safe) {
                        self.detected = true;
                        return (Vec::new(), true);
                    }
                    if !safe.is_empty() {
                        out.push(ModelStreamEvent::AssistantTextDelta { block_id, text: safe });
                    }
                }
                ModelStreamEvent::ResponseCompleted { .. }
                | ModelStreamEvent::ResponseIncomplete { .. } => {
                    self.flush_candidate(&mut out);
                    out.push(event);
                }
                other => out.push(other),
            }
        }
        (out, false)
    }

    /// Final full-output verification before a completed attempt is committed.
    #[must_use]
    pub(crate) fn check_output(output: &NormalizedModelOutput, tools_exposed: bool) -> bool {
        if !tools_exposed {
            return false;
        }
        let mut scanner = Self::new(true);
        let mut sink = String::new();
        for block in &output.assistant_blocks {
            if scanner.feed_text(block.block_id, &block.text, &mut sink) {
                return true;
            }
            scanner.flush_held_into(&mut sink);
            scanner.on_newline();
            sink.clear();
        }
        false
    }

    fn flush_candidate(&mut self, out: &mut Vec<ModelStreamEvent>) {
        if !self.candidate.is_empty()
            && let Some(block_id) = self.held_block.take()
        {
            let text = std::mem::take(&mut self.candidate);
            out.push(ModelStreamEvent::AssistantTextDelta { block_id, text });
        } else {
            self.held_block = None;
            self.candidate.clear();
        }
    }

    fn flush_held_into(&mut self, safe: &mut String) {
        if !self.candidate.is_empty() {
            safe.push_str(&self.candidate);
            self.candidate.clear();
        }
        self.held_block = None;
    }

    fn feed_text(&mut self, block_id: ModelContentBlockId, text: &str, safe: &mut String) -> bool {
        for ch in text.chars() {
            if !self.candidate.is_empty() {
                if self.push_candidate_char(block_id, ch, safe) {
                    return true;
                }
                continue;
            }
            if ch == '<' && self.outside_code() {
                self.finish_inline_run();
                if self.outside_code() {
                    self.held_block = Some(block_id);
                    self.candidate.push('<');
                    continue;
                }
            }
            self.advance_markdown(ch);
            safe.push(ch);
        }
        false
    }

    fn push_candidate_char(
        &mut self,
        block_id: ModelContentBlockId,
        ch: char,
        safe: &mut String,
    ) -> bool {
        self.candidate.push(ch);
        loop {
            match classify_candidate(&self.candidate) {
                CandidateMatch::Complete => return true,
                CandidateMatch::Prefix if self.candidate.len() < MAX_CANDIDATE_BYTES => {
                    return false;
                }
                CandidateMatch::Prefix | CandidateMatch::Mismatch => {
                    // Flush bytes up to any later `<` inside the candidate, keeping a nested `<`
                    // as the start of a fresh candidate.
                    if let Some(next_lt) = self.candidate[1..].find('<') {
                        let split = 1 + next_lt;
                        let prefix: String = self.candidate.drain(..split).collect();
                        for emitted in prefix.chars() {
                            self.advance_markdown(emitted);
                            safe.push(emitted);
                        }
                        self.finish_inline_run();
                        if !self.outside_code() {
                            let rest = std::mem::take(&mut self.candidate);
                            self.held_block = None;
                            for emitted in rest.chars() {
                                self.advance_markdown(emitted);
                                safe.push(emitted);
                            }
                            return false;
                        }
                        self.held_block = Some(block_id);
                    } else {
                        let flushed = std::mem::take(&mut self.candidate);
                        self.held_block = None;
                        for emitted in flushed.chars() {
                            self.advance_markdown(emitted);
                            safe.push(emitted);
                        }
                        return false;
                    }
                }
            }
        }
    }

    fn outside_code(&self) -> bool {
        self.in_fence.is_none() && self.in_inline_ticks == 0
    }

    fn finish_inline_run(&mut self) {
        if self.inline_run == 0 {
            return;
        }
        let run = std::mem::take(&mut self.inline_run);
        if self.in_fence.is_some() {
            return;
        }
        if self.in_inline_ticks == 0 {
            self.in_inline_ticks = run;
        } else if self.in_inline_ticks == run {
            self.in_inline_ticks = 0;
        }
    }

    fn advance_markdown(&mut self, ch: char) {
        if ch == '\r' {
            return;
        }
        if ch == '\n' {
            self.on_newline();
            return;
        }
        if ch != ' ' && ch != '\t' {
            self.line_had_content = true;
        }
        if self.in_fence.is_none() {
            if ch == '`' {
                self.inline_run += 1;
            } else {
                self.finish_inline_run();
            }
        }
        self.line_state = match self.line_state {
            LineFenceState::LeadingSpaces(spaces) => match ch {
                ' ' if spaces < 3 => LineFenceState::LeadingSpaces(spaces + 1),
                '`' | '~' => LineFenceState::FenceChars { ch, count: 1 },
                _ => LineFenceState::Other,
            },
            LineFenceState::FenceChars { ch: fch, count } => {
                if ch == fch {
                    LineFenceState::FenceChars { ch: fch, count: count + 1 }
                } else if count >= 3 {
                    if self.in_fence.is_some() {
                        if ch == ' ' || ch == '\t' {
                            LineFenceState::ClosingSpaces { ch: fch, count }
                        } else {
                            LineFenceState::Other
                        }
                    } else {
                        LineFenceState::FenceInfo {
                            ch: fch,
                            count,
                            invalid_backtick: fch == '`' && ch == '`',
                        }
                    }
                } else {
                    LineFenceState::Other
                }
            }
            LineFenceState::FenceInfo { ch: fch, count, invalid_backtick } => {
                LineFenceState::FenceInfo {
                    ch: fch,
                    count,
                    invalid_backtick: invalid_backtick || (fch == '`' && ch == '`'),
                }
            }
            LineFenceState::ClosingSpaces { ch: fch, count } => {
                if ch == ' ' || ch == '\t' {
                    LineFenceState::ClosingSpaces { ch: fch, count }
                } else {
                    LineFenceState::Other
                }
            }
            LineFenceState::Other => LineFenceState::Other,
        };
    }

    fn on_newline(&mut self) {
        self.finish_inline_run();
        match self.in_fence {
            None => {
                let opened = match self.line_state {
                    LineFenceState::FenceChars { ch, count } if count >= 3 => Some((ch, count)),
                    LineFenceState::FenceInfo { ch, count, invalid_backtick: false }
                        if count >= 3 =>
                    {
                        Some((ch, count))
                    }
                    _ => None,
                };
                if let Some(fence) = opened {
                    self.in_fence = Some(fence);
                    self.in_inline_ticks = 0;
                } else if !self.line_had_content {
                    // Blank lines end unclosed Markdown inline code spans.
                    self.in_inline_ticks = 0;
                }
            }
            Some((open_ch, open_len)) => {
                let closed = matches!(
                    self.line_state,
                    LineFenceState::FenceChars { ch, count }
                        | LineFenceState::ClosingSpaces { ch, count }
                        if ch == open_ch && count >= open_len
                );
                if closed {
                    self.in_fence = None;
                }
            }
        }
        self.line_state = LineFenceState::LeadingSpaces(0);
        self.line_had_content = false;
    }
}

fn classify_candidate(candidate: &str) -> CandidateMatch {
    let dsml = classify_dsml(candidate);
    if dsml == CandidateMatch::Complete {
        return CandidateMatch::Complete;
    }
    let legacy = classify_legacy_tool_marker(candidate);
    if legacy == CandidateMatch::Complete {
        return CandidateMatch::Complete;
    }
    if dsml == CandidateMatch::Prefix || legacy == CandidateMatch::Prefix {
        CandidateMatch::Prefix
    } else {
        CandidateMatch::Mismatch
    }
}

fn classify_legacy_tool_marker(candidate: &str) -> CandidateMatch {
    if candidate.starts_with(LEGACY_TOOL_PREFIX) {
        CandidateMatch::Complete
    } else if LEGACY_TOOL_PREFIX.starts_with(candidate) {
        CandidateMatch::Prefix
    } else {
        CandidateMatch::Mismatch
    }
}

fn is_bar(ch: char) -> bool {
    ch == '\u{FF5C}' || ch == '|'
}

fn consume_bars(input: &str) -> Result<(&str, usize), CandidateMatch> {
    if input.is_empty() {
        return Err(CandidateMatch::Prefix);
    }
    let mut count = 0;
    let mut rest = input;
    while let Some(ch) = rest.chars().next() {
        if !is_bar(ch) {
            break;
        }
        count += 1;
        if count > 2 {
            return Err(CandidateMatch::Mismatch);
        }
        rest = &rest[ch.len_utf8()..];
    }
    if count == 0 { Err(CandidateMatch::Mismatch) } else { Ok((rest, count)) }
}

fn classify_dsml(candidate: &str) -> CandidateMatch {
    let Some(mut rest) = candidate.strip_prefix('<') else {
        return CandidateMatch::Mismatch;
    };
    if rest.is_empty() {
        return CandidateMatch::Prefix;
    }
    if let Some(after_slash) = rest.strip_prefix('/') {
        rest = after_slash;
    }
    rest = match consume_bars(rest) {
        Ok((after, _)) => after,
        Err(status) => return status,
    };
    if rest.is_empty() {
        return CandidateMatch::Prefix;
    }
    if let Some(after_dsml) = rest.strip_prefix("DSML") {
        rest = after_dsml;
    } else if "DSML".starts_with(rest) {
        return CandidateMatch::Prefix;
    } else {
        return CandidateMatch::Mismatch;
    }
    rest = match consume_bars(rest) {
        Ok((after, _)) => after,
        Err(status) => return status,
    };
    let mut spaces = 0;
    while let Some(after_space) = rest.strip_prefix(' ') {
        spaces += 1;
        if spaces > 2 {
            return CandidateMatch::Mismatch;
        }
        rest = after_space;
    }
    if rest.is_empty() {
        return CandidateMatch::Prefix;
    }
    for keyword in DSML_KEYWORDS {
        if let Some(after) = rest.strip_prefix(keyword) {
            if after.is_empty() {
                return CandidateMatch::Prefix;
            }
            if after.starts_with([' ', '>', '\n', '\r', '\t']) {
                return CandidateMatch::Complete;
            }
            return CandidateMatch::Mismatch;
        }
        if keyword.starts_with(rest) {
            return CandidateMatch::Prefix;
        }
    }
    CandidateMatch::Mismatch
}

#[cfg(test)]
#[path = "leaked_tool_markup_tests.rs"]
mod tests;
