use super::{TextField, Utf8Span};

fn managed_line(line: &str) -> bool {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("相关：").or_else(|| trimmed.strip_prefix("相关:"));
    let Some(mut rest) = rest else { return false };
    let mut count = 0;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return count > 0;
        }
        let Some(after) = rest.strip_prefix("[[") else { return false };
        let Some(end) = after.find("]]") else { return false };
        if after[..end].trim().is_empty() || after[..end].contains("[[") {
            return false;
        }
        count += 1;
        rest = &after[end + 2..];
    }
}
#[derive(Clone, Copy)]
pub(super) struct BodyLine {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) code: bool,
    pub(super) skip: bool,
    pub(super) managed: bool,
}
pub(super) fn body_lines(body: &str) -> Vec<BodyLine> {
    let mut result = vec![];
    let mut offset = 0;
    let mut fence: Option<(char, usize)> = None;
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        let marker = if indent <= 3 {
            trimmed
                .chars()
                .next()
                .filter(|c| *c == '`' || *c == '~')
                .map(|c| (c, trimmed.chars().take_while(|x| *x == c).count()))
                .filter(|(_, n)| *n >= 3)
        } else {
            None
        };
        let mut skip = false;
        if let Some((c, n)) = marker {
            if let Some((f, k)) = fence {
                if c == f && n >= k && trimmed[n..].trim().is_empty() {
                    skip = true;
                    fence = None
                }
            } else {
                skip = true;
                fence = Some((c, n));
            }
        }
        let code = fence.is_some() || indent >= 4 || line.starts_with('\t');
        let managed = !skip && !code && managed_line(line);
        result.push(BodyLine { start: offset, end: offset + line.len(), code, skip, managed });
        offset += line.len();
    }
    result
}
/// Exact managed-link lines only. Ordinary prose beginning with 相关： remains.
pub fn strip_managed_wikilink_lines(body: &str) -> (String, Vec<Utf8Span>) {
    let mut result = String::new();
    let mut ranges = vec![];
    for line in body_lines(body) {
        if line.managed {
            ranges.push(Utf8Span { field: TextField::Body, start: line.start, end: line.end })
        } else {
            result.push_str(&body[line.start..line.end])
        }
    }
    // Adding the separator newline before a managed footer must not change
    // the content fingerprint or embedding input. Internal newlines remain.
    result.truncate(result.trim_end_matches(['\r', '\n']).len());
    (result, ranges)
}
