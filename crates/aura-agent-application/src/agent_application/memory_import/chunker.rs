//! UTF-8-safe source text chunking for model-organized memory imports.

pub(super) const MAX_CHUNK_BYTES: usize = 12_288;
pub(super) const MAX_CHUNKS: usize = 8;

/// Splits `text` into at most `max_chunks` UTF-8-safe slices, each at most `max_bytes` bytes.
/// Prefers breaking at paragraph boundaries (`\n\n`), then newlines (`\n`), then char boundaries.
pub(super) fn chunk_source_text(text: &str, max_bytes: usize, max_chunks: usize) -> Vec<String> {
    if text.trim().is_empty() || max_bytes == 0 || max_chunks == 0 {
        return Vec::new();
    }
    if text.len() <= max_bytes {
        return vec![text.to_owned()];
    }
    let mut chunks = Vec::new();
    let mut rest = text;
    while !rest.is_empty() && chunks.len() < max_chunks {
        if rest.len() <= max_bytes {
            chunks.push(rest.to_owned());
            break;
        }
        let split_at = find_split_boundary(rest, max_bytes);
        let (head, tail) = rest.split_at(split_at);
        if !head.trim().is_empty() {
            chunks.push(head.to_owned());
        }
        rest = tail.trim_start_matches(['\r', '\n']);
    }
    chunks
}

fn find_split_boundary(text: &str, limit: usize) -> usize {
    let mut safe = limit.min(text.len());
    while safe > 0 && !text.is_char_boundary(safe) {
        safe -= 1;
    }
    if safe == 0 {
        return text.chars().next().map_or(text.len(), char::len_utf8);
    }
    let window = &text[..safe];
    let min_preferred = safe / 3;
    if let Some(pos) = window.rfind("\n\n")
        && pos >= min_preferred
    {
        return pos + 2;
    }
    if let Some(pos) = window.rfind('\n')
        && pos >= min_preferred
    {
        return pos + 1;
    }
    safe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_cjk_and_emoji_without_splitting_utf8() {
        let paragraph = "中文记忆测试 🚀 包含多字节字符与偏好说明。\n\n";
        let text = paragraph.repeat(40);
        let chunks = chunk_source_text(&text, 300, 8);
        assert!(chunks.len() > 1);
        assert!(chunks.len() <= 8);
        for chunk in &chunks {
            assert!(chunk.len() <= 300);
            assert!(!chunk.trim().is_empty());
        }
    }

    #[test]
    fn handles_single_line_oversized_text() {
        let text = "界".repeat(200);
        let chunks = chunk_source_text(&text, 100, 8);
        assert!(chunks.len() >= 6);
        assert!(chunks.iter().all(|c| c.len() <= 100));
    }

    #[test]
    fn returns_empty_for_blank_input() {
        assert!(chunk_source_text("   \n\t  ", 100, 4).is_empty());
    }
}
