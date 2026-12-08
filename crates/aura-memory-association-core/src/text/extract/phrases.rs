use super::*;

impl TextEngine {
    fn push_name(
        &self,
        original: &str,
        units: &[Unit],
        field: TextField,
        rule: (RareKind, f64, &str),
        out: &mut TextFeatures,
    ) {
        if out.rare_seeds.len() >= self.config.max_tokens {
            out.truncated = true;
            return;
        }
        if !self.plausible_name(units) {
            return;
        }
        let (kind, grade, reason) = rule;
        let sp = span(field, units);
        let canonical = units.iter().map(|u| u.ch).filter(|c| !c.is_whitespace()).collect();
        out.rare_seeds.push(RareSeed {
            canonical,
            surface: original[sp.start..sp.end].into(),
            span: sp,
            surface_score: grade,
            type_guess: Some(kind),
            origin: TermOrigin::AuraRule,
            reasons: vec![reason.into()],
        });
    }
    fn verb_length(&self, units: &[Unit]) -> usize {
        let mut best = 0;
        let mut s = String::new();
        for u in units.iter().take(4) {
            if !is_han(u.ch) {
                break;
            }
            s.push(u.ch);
            if self.dictionary.entries.get(&s).is_some_and(|d| d.verb && d.frequency >= 30) {
                best = s.chars().count()
            }
        }
        if units.first().is_some_and(|u| u.ch == '的') {
            best = best.max(1)
        }
        best
    }
    pub(super) fn contextual_phrases(
        &self,
        original: &str,
        units: &[Unit],
        field: TextField,
        lexical: &[Token],
        bounds: (&BTreeMap<usize, usize>, &BTreeMap<usize, usize>),
        out: &mut TextFeatures,
    ) {
        let (by_start, by_end) = bounds;
        const PREFIXES: &[&str] =
            &["由", "找", "联系", "交给", "咨询", "询问", "名为", "叫作", "代号", "称作"];
        const SUFFIXES: &[(&str, RareKind)] = &[
            ("小组", RareKind::Group),
            ("团队", RareKind::Group),
            ("工作室", RareKind::Group),
            ("实验室", RareKind::Group),
            ("公司", RareKind::Group),
            ("社", RareKind::Group),
            ("协会", RareKind::Group),
            ("基金会", RareKind::Group),
            ("俱乐部", RareKind::Group),
            ("剧团", RareKind::Group),
            ("乐团", RareKind::Group),
            ("学院", RareKind::Group),
            ("出版社", RareKind::Group),
            ("服务", RareKind::Service),
            ("系统", RareKind::Service),
            ("项目", RareKind::Project),
            ("计划", RareKind::Project),
            ("工程", RareKind::Project),
            ("产品", RareKind::Product),
            ("平台", RareKind::Product),
            ("引擎", RareKind::Product),
            ("茶具", RareKind::Product),
            ("书店", RareKind::Product),
            ("画廊", RareKind::Product),
            ("花店", RareKind::Product),
            ("商店", RareKind::Product),
            ("咖啡馆", RareKind::Product),
            ("餐厅", RareKind::Product),
            ("检索器", RareKind::Product),
            ("导出器", RareKind::Product),
            ("编辑器", RareKind::Product),
            ("转换器", RareKind::Product),
            ("扫描器", RareKind::Product),
            ("阅读器", RareKind::Product),
            ("同步器", RareKind::Product),
            ("调度器", RareKind::Product),
            ("浏览器", RareKind::Product),
            ("客户端", RareKind::Product),
            ("应用", RareKind::Product),
        ];
        for i in 0..units.len() {
            if out.rare_seeds.len() >= self.config.max_tokens {
                out.truncated = true;
                return;
            }
            if !units[i].ch.is_alphabetic() {
                continue;
            }
            let before = word(&units[i.saturating_sub(16)..i]);
            let prefix = PREFIXES.iter().any(|p| before.trim_end().ends_with(p));
            let boundary = i == 0
                || units[i - 1].ch.is_whitespace()
                || "，。；：:、（(【[“\"".contains(units[i - 1].ch);
            // Strong introducers allow names/nicknames outside a surname list.
            // A closing predicate or punctuation must identify the other side.
            if prefix {
                let mut end = i;
                let max = units.len().min(i + 48);
                while end < max {
                    if end > i && self.verb_length(&units[end..]) >= 2 {
                        break;
                    }
                    let c = units[end].ch;
                    if !(c.is_alphabetic() || c.is_whitespace() || c == '\'' || c == '-') {
                        break;
                    }
                    if end > i && is_han(c) && !is_han(units[i].ch) {
                        break;
                    }
                    end += 1;
                }
                while end > i && units[end - 1].ch.is_whitespace() {
                    end -= 1
                }
                if end > i {
                    self.push_name(original,&units[i..end],field,(RareKind::ProperWord, 0.96, "bounded explicit name introducer with closing boundary; identity unresolved"),out);
                }
            }
            let begins_generic = PREFIXES
                .iter()
                .chain(["请", "让", "给", "向", "把", "对", "在", "为", "与", "和", "先"].iter())
                .any(|p| starts(units, i, p));
            if boundary && is_han(units[i].ch) && !begins_generic {
                let mut options = vec![];
                for len in 2..=3 {
                    if i + len > units.len() || !units[i..i + len].iter().all(|u| is_han(u.ch)) {
                        break;
                    }
                    let after = &units[i + len..];
                    let v = self.verb_length(after);
                    if v > 0 && self.plausible_name(&units[i..i + len]) {
                        options.push((v, len));
                    }
                }
                // Longest following dictionary verb prevents taking its first
                // character as part of a novel name (X维护 vs X维 + 护).
                options.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                if let Some((_, len)) = options.first() {
                    self.push_name(
                        original,
                        &units[i..i + len],
                        field,
                        (
                            RareKind::ProperWord,
                            0.92,
                            "short subject at sentence boundary before dictionary verb/possessive",
                        ),
                        out,
                    );
                }
                for len in 2..=6 {
                    if i + len > units.len() || !units[i..i + len].iter().all(|u| is_han(u.ch)) {
                        break;
                    }
                    if let Some((_, kind)) =
                        SUFFIXES.iter().find(|(s, _)| starts(units, i + len, s))
                    {
                        self.push_name(
                            original,
                            &units[i..i + len],
                            field,
                            (
                                *kind,
                                0.94,
                                "rare modifier before explicit group/service/product suffix",
                            ),
                            out,
                        );
                        break;
                    }
                }
            }
        }
        // Multiword Latin names retain one original span and a space-folded
        // key. Do not turn two separate capitalized words into noisy-OR votes.
        for i in 0..lexical.len() {
            let first = &lexical[i];
            if first.kind != TokenKind::EnglishWord
                || !first.surface.nfkc().next().is_some_and(|c| c.is_uppercase())
            {
                continue;
            }
            let mut end = i + 1;
            while end < lexical.len() && end < i + 3 {
                let next = &lexical[end];
                let prev = &lexical[end - 1];
                if next.kind != TokenKind::EnglishWord
                    || !next.surface.nfkc().next().is_some_and(|c| c.is_uppercase())
                    || !original[prev.span.end..next.span.start].chars().all(char::is_whitespace)
                {
                    break;
                }
                end += 1;
            }
            if end - i < 2 {
                continue;
            }
            let last = &lexical[end - 1];
            let a = by_start.get(&first.span.start).copied().unwrap_or(0);
            let b = by_end.get(&last.span.end).copied().map_or(a, |v| v + 1);
            let before = word(&units[a.saturating_sub(16)..a]);
            let boundary = a == 0
                || units[a - 1].ch.is_whitespace()
                || "，。；：:、（(【[“\"".contains(units[a - 1].ch);
            if boundary || PREFIXES.iter().any(|p| before.trim_end().ends_with(p)) {
                self.push_name(
                    original,
                    &units[a..b],
                    field,
                    (
                        RareKind::Person,
                        0.95,
                        "bounded multiword capitalized name; no alias or homonym resolution",
                    ),
                    out,
                );
            }
        }
    }
}
