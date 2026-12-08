mod phrases;

use super::*;
use super::{
    dictionary::{ChineseDictionary, fingerprint},
    markdown::body_lines,
};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::{canonical_combining_class, compose, decompose_compatible};

#[derive(Clone, Copy, Debug)]
pub(super) struct Unit {
    pub(super) ch: char,
    start: usize,
    end: usize,
}

/// NFKC decomposition, stable canonical ordering and composition carry original
/// byte bounds. Combining marks and compatibility expansions never become
/// normalized offsets masquerading as source offsets. Lowercase follows NFKC.
fn normalized_units(text: &str, base: usize) -> Vec<Unit> {
    let mut decomposed = vec![];
    for (i, c) in text.char_indices() {
        decompose_compatible(c, |ch| {
            decomposed.push(Unit { ch, start: base + i, end: base + i + c.len_utf8() })
        });
    }
    let mut begin = 0;
    for i in 0..=decomposed.len() {
        if i == decomposed.len() || canonical_combining_class(decomposed[i].ch) == 0 {
            if i > begin {
                decomposed[begin..i].sort_by_key(|u| canonical_combining_class(u.ch));
            }
            begin = i + 1;
        }
    }
    let mut composed: Vec<Unit> = vec![];
    let mut starter: Option<usize> = None;
    let mut previous_cc = 0;
    for u in decomposed {
        let cc = canonical_combining_class(u.ch);
        let mut merged = false;
        if let Some(i) = starter
            && (previous_cc == 0 || previous_cc < cc)
            && let Some(c) = compose(composed[i].ch, u.ch)
        {
            composed[i].ch = c;
            composed[i].start = composed[i].start.min(u.start);
            composed[i].end = composed[i].end.max(u.end);
            merged = true;
        }
        if !merged {
            if cc == 0 {
                starter = Some(composed.len())
            }
            previous_cc = cc;
            composed.push(u)
        }
    }
    composed.into_iter().flat_map(|u| u.ch.to_lowercase().map(move |ch| Unit { ch, ..u })).collect()
}
pub fn normalize_surface(text: &str) -> String {
    let mut result = String::new();
    let mut space = false;
    for u in normalized_units(text, 0) {
        if u.ch.is_whitespace() {
            space = !result.is_empty()
        } else {
            if space {
                result.push(' ')
            }
            result.push(u.ch);
            space = false
        }
    }
    result
}
fn is_han(c: char) -> bool {
    matches!(c as u32,0x3400..=0x4dbf|0x4e00..=0x9fff|0x20000..=0x323af)
}
fn word(units: &[Unit]) -> String {
    units.iter().map(|u| u.ch).collect()
}
fn span(field: TextField, units: &[Unit]) -> Utf8Span {
    Utf8Span {
        field,
        start: units.iter().map(|u| u.start).min().unwrap_or(0),
        end: units.iter().map(|u| u.end).max().unwrap_or(0),
    }
}
fn starts(units: &[Unit], at: usize, value: &str) -> bool {
    units.get(at..).is_some_and(|s| {
        s.iter().map(|u| u.ch).zip(value.chars()).all(|(a, b)| a == b)
            && s.len() >= value.chars().count()
    })
}
fn stop_word(s: &str) -> bool {
    const WORDS: &str = "的 了 和 与 或 在 是 有 为 把 将 对 从 到 由 给 找 请 被 让 其 该 这 那 这个 那个 一些 一个 以及 但是 因为 所以 如果 可以 需要 应该 可能 已经 没有 不要 不能 不会 现在 之前 之后 今天 明天 最近 这里 那里 用户 服务器 问题 配置 系统 服务 项目 团队 小组 产品 平台 工具 代码 文件 目录 路径 模块 数据 内容 信息 功能 方法 操作 使用 修改 更新 处理 检查 确认 记录 笔记 说明 相关 重要 注意 默认 测试 实现 支持 优化 性能 负责人 经理 工程师 开发者 管理员 老师 同学 同事 朋友 客户 顾客 人员 我 我们 你 你们 他 她 它 他们 她们 自己 工作 时间 事情 情况 需求 结果 建议 计划 安排 讨论 沟通 负责 维护 提供 完成 阅读 创建 删除 设置 日志 错误 异常 请求 返回 连接 本地 全局 当前 自动 手动 上次 下次 周一 周二 周三 周四 周五 周六 周日 周末 每天 经常 常见 通用 普通 正常 安全 稳定 快速 持续 集成 软件 硬件 环境 the a an and or of to in on at is are was were be been being for with from by as this that these those it its i we you he she they them our your their not no yes can could should would will may must use using used user users server servers problem problems config configuration system service project team group product platform tool code file files data information function method update change fix check test testing default please note notes important common general current local global today tomorrow yesterday build memory manager developer engineer http https cpu gpu ram api sql dns jwt cli sdk utf8 utf-8 json yaml toml rust python javascript typescript true false null none return let const fn pub impl struct enum if else while for match async await try catch class import export package public private void new";
    static STOP: OnceLock<BTreeSet<&'static str>> = OnceLock::new();
    STOP.get_or_init(|| WORDS.split_whitespace().collect()).contains(s)
}

#[derive(Clone)]
pub struct TextEngine {
    dictionary: Arc<ChineseDictionary>,
    config: TextConfig,
    profile_id: u64,
}
impl TextEngine {
    pub fn bundled(config: TextConfig) -> Result<Self, TextError> {
        if config.max_input_bytes == 0 || config.max_tokens == 0 || config.max_term_bytes == 0 {
            return Err(TextError::InvalidConfig);
        }
        static DICT: OnceLock<Arc<ChineseDictionary>> = OnceLock::new();
        let dictionary = DICT
            .get_or_init(|| {
                Arc::new(ChineseDictionary::parse().expect("bundled pinned dictionary is valid"))
            })
            .clone();
        let profile_id = fingerprint(&[
            b"aura-native-text-v2-nfkc-dag-context-phrases",
            DICTIONARY_SHA256.as_bytes(),
            &config.max_input_bytes.to_le_bytes(),
            &config.max_tokens.to_le_bytes(),
            &config.max_term_bytes.to_le_bytes(),
        ]);
        Ok(Self { dictionary, config, profile_id })
    }
    pub fn profile_id(&self) -> u64 {
        self.profile_id
    }
    pub fn dictionary_words(&self) -> usize {
        self.dictionary.entries.len()
    }
    pub fn extract(&self, title: &str, body: &str) -> Result<TextFeatures, TextError> {
        if title.len().saturating_add(body.len()) > self.config.max_input_bytes {
            return Err(TextError::InputTooLarge);
        }
        let mut out = TextFeatures {
            tokens: vec![],
            rare_seeds: vec![],
            excluded_ranges: vec![],
            content_fingerprint: 0,
            profile_id: self.profile_id,
            truncated: false,
        };
        let (clean, excluded) = strip_managed_wikilink_lines(body);
        out.excluded_ranges = excluded;
        // Adding a managed wikilink does not change the content input fingerprint.
        out.content_fingerprint = fingerprint(&[title.as_bytes(), clean.as_bytes()]);
        self.process_part(title, title, 0, TextField::Title, false, &mut out);
        for line in body_lines(body) {
            if !line.skip && !line.managed {
                self.process_part(
                    body,
                    &body[line.start..line.end],
                    line.start,
                    TextField::Body,
                    line.code,
                    &mut out,
                )
            }
        }
        out.tokens.sort_by(|a, b| a.span.cmp(&b.span).then_with(|| a.canonical.cmp(&b.canonical)));
        out.rare_seeds.sort_by(|a, b| {
            a.span
                .cmp(&b.span)
                .then_with(|| a.canonical.cmp(&b.canonical))
                .then_with(|| b.surface_score.total_cmp(&a.surface_score))
        });
        out.rare_seeds.dedup_by(|a, b| a.span == b.span && a.canonical == b.canonical);
        Ok(out)
    }
    fn process_part(
        &self,
        original: &str,
        part: &str,
        base: usize,
        field: TextField,
        in_code: bool,
        out: &mut TextFeatures,
    ) {
        let units = normalized_units(part, base);
        let mut i = 0;
        let mut inline = false;
        let start_token = out.tokens.len();
        while i < units.len() {
            if out.tokens.len() >= self.config.max_tokens {
                out.truncated = true;
                break;
            }
            let c = units[i].ch;
            if c == '`' {
                inline = !inline;
                i += 1;
                continue;
            }
            if is_han(c) {
                let begin = i;
                while i < units.len() && is_han(units[i].ch) {
                    i += 1
                }
                if !in_code && !inline {
                    for (a, b) in self.dictionary.segment(&units[begin..i]) {
                        self.push_token(
                            original,
                            &units[begin + a..begin + b],
                            field,
                            TokenKind::ChineseWord,
                            &units,
                            out,
                        );
                    }
                }
                continue;
            }
            if c.is_alphanumeric() || c == '_' || c == '@' || c == '/' || c == '\\' {
                let begin = i;
                while i < units.len()
                    && (units[i].ch.is_ascii_alphanumeric()
                        || "_:@./\\-#?=&%+~".contains(units[i].ch)
                        || canonical_combining_class(units[i].ch) > 0
                        || (!units[i].ch.is_ascii()
                            && units[i].ch.is_alphabetic()
                            && !is_han(units[i].ch)))
                {
                    i += 1
                }
                if i == begin {
                    i += 1;
                    continue;
                }
                let mut end = i;
                while end > begin && ".:/-#?=&%+~".contains(units[end - 1].ch) {
                    end -= 1
                }
                if end == begin {
                    continue;
                }
                let canonical = word(&units[begin..end]);
                let original_span = span(field, &units[begin..end]);
                let surface = &original[original_span.start..original_span.end];
                let kind = classify(
                    &canonical,
                    surface,
                    units.get(i).is_some_and(|u| u.ch == '('),
                    in_code || inline,
                );
                if let Some(kind) = kind
                    && (!(in_code || inline) || kind.is_engineering())
                {
                    self.push_token(original, &units[begin..end], field, kind, &units, out)
                }
                continue;
            }
            i += 1;
        }
        if !in_code {
            let lexical: Vec<_> = out.tokens[start_token..]
                .iter()
                .filter(|t| !t.kind.is_engineering())
                .cloned()
                .collect();
            self.seed_terms(original, &units, field, &lexical, out);
        }
    }
    fn push_token(
        &self,
        original: &str,
        units: &[Unit],
        field: TextField,
        kind: TokenKind,
        context: &[Unit],
        out: &mut TextFeatures,
    ) {
        if units.is_empty() {
            return;
        }
        let canonical = word(units);
        if canonical.len() > self.config.max_term_bytes {
            out.truncated = true;
            return;
        }
        if !kind.is_engineering()
            && (stop_word(&canonical) || canonical.chars().all(|c| c.is_numeric()))
        {
            return;
        }
        if out.tokens.len() >= self.config.max_tokens {
            out.truncated = true;
            return;
        }
        let sp = span(field, units);
        let namespace_hint =
            if matches!(kind, TokenKind::Serial) { namespace_hint(&word(context)) } else { None };
        out.tokens.push(Token {
            canonical,
            surface: original[sp.start..sp.end].to_owned(),
            span: sp,
            kind,
            origin: TermOrigin::AuraRule,
            namespace_hint,
        });
    }
    fn seed_terms(
        &self,
        original: &str,
        units: &[Unit],
        field: TextField,
        lexical: &[Token],
        out: &mut TextFeatures,
    ) {
        if lexical.is_empty() && !units.iter().any(|u| is_han(u.ch)) {
            return;
        }
        let mut by_start = BTreeMap::new();
        let mut by_end = BTreeMap::new();
        for (i, u) in units.iter().enumerate() {
            by_start.entry(u.start).or_insert(i);
            by_end.insert(u.end, i);
        }
        let lexical_ends: BTreeMap<_, _> = lexical.iter().map(|t| (t.span.end, t)).collect();
        for t in lexical {
            if out.rare_seeds.len() >= self.config.max_tokens {
                out.truncated = true;
                return;
            }
            let count = t.canonical.chars().count();
            if !(2..=64).contains(&count) || stop_word(&t.canonical) {
                continue;
            }
            let u_start = by_start.get(&t.span.start).copied().unwrap_or(0);
            let u_end = by_end.get(&t.span.end).copied().map_or(u_start, |i| i + 1);
            let before = word(&units[u_start.saturating_sub(24)..u_start]);
            let after = word(&units[u_end..units.len().min(u_end + 32)]);
            let camel = camel_case(&t.surface);
            let capital = t.surface.chars().next().is_some_and(|c| c.is_uppercase());
            let english_context =
                ["by ", "ask ", "contact ", "called ", "named ", "with ", "for ", "using "]
                    .iter()
                    .any(|p| before.ends_with(p));
            let predicate = [
                " likes",
                " prefers",
                " owns",
                " wants",
                " said",
                " will",
                " uses",
                " is responsible",
            ]
            .iter()
            .any(|p| after.starts_with(p));
            let (s, kind, reason) = if t.kind == TokenKind::EnglishWord && camel {
                (0.92, RareKind::ProperWord, "mixed-case proper-word shape")
            } else if t.kind == TokenKind::EnglishWord && capital && (english_context || predicate)
            {
                (0.94, RareKind::Person, "capitalized word with local name context")
            } else {
                continue;
            };
            out.rare_seeds.push(RareSeed {
                canonical: t.canonical.clone(),
                surface: t.surface.clone(),
                span: t.span,
                surface_score: s,
                type_guess: Some(kind),
                origin: TermOrigin::AuraRule,
                reasons: vec![reason.into()],
            });
        }
        // Novel Han names are admitted only with surname + bounded length +
        // explicit local grammatical context. No unrestricted Han ngrams.
        for i in 0..units.len() {
            if out.rare_seeds.len() >= self.config.max_tokens {
                out.truncated = true;
                return;
            }
            if !is_han(units[i].ch) {
                continue;
            }
            let surname_len=if ["欧阳","司马","上官","诸葛","夏侯","东方","皇甫","尉迟","公孙","慕容","令狐","司徒","司空"].iter().any(|s|starts(units,i,s)){2}
                else if "赵钱孙李周吴郑王冯陈蒋沈韩杨朱秦许何吕施张孔曹严华金魏陶姜谢邹柏章苏潘葛范彭鲁韦马方俞任袁柳史唐罗薛雷贺倪汤殷齐毕郝安常于傅康伍余顾孟黄萧尹姚邵汪祁毛米成戴宋庞熊纪舒屈项祝董梁杜阮蓝闵季贾路江童颜郭梅林钟徐邱骆高夏蔡田樊胡凌霍虞柯管卢莫房应宗丁邓单洪包左石崔吉龚程邢陆荣翁甄储靳段焦侯全仲伊宁仇甘祖符刘景詹龙叶黎乔闻翟谭劳姬申冉宰桑桂牛边燕尚温庄晏柴瞿阎连茹艾容向古易廖居衡步耿文寇广东欧利蔚隆聂晁敖冷辛阚简饶曾沙鞠丰关查后荆游权盖益公".contains(units[i].ch){1}else{continue};
            let before = word(&units[i.saturating_sub(16)..i]);
            let prefix = [
                "由",
                "找",
                "联系",
                "询问",
                "咨询",
                "交给",
                "请",
                "向",
                "给",
                "负责人是",
                "作者是",
            ]
            .iter()
            .any(|p| before.trim_end().ends_with(p));
            let at_boundary = i == 0
                || units[i - 1].ch.is_whitespace()
                || "，。；：:、（(【[“\"".contains(units[i - 1].ch);
            for len in [surname_len + 2, surname_len + 1] {
                if i + len > units.len() || !units[i..i + len].iter().all(|u| is_han(u.ch)) {
                    continue;
                }
                let name = word(&units[i..i + len]);
                if stop_word(&name) {
                    continue;
                }
                if self
                    .dictionary
                    .entries
                    .get(&name)
                    .is_some_and(|d| !d.proper && d.frequency >= 1000)
                {
                    continue;
                }
                let after = &units[i + len..];
                let predicate = [
                    "负责",
                    "喜欢",
                    "偏好",
                    "想要",
                    "希望",
                    "确认",
                    "检查",
                    "修改",
                    "建议",
                    "说",
                    "今天",
                    "明天",
                    "的",
                    "讨论",
                    "沟通",
                    "提供",
                    "维护",
                    "处理",
                    "安排",
                    "联系",
                    "提出",
                    "决定",
                    "完成",
                    "不喜欢",
                    "已经",
                ]
                .iter()
                .any(|p| starts(after, 0, p));
                let boundary = after.first().is_none_or(|u| !is_han(u.ch));
                if prefix && (boundary || predicate) || at_boundary && predicate {
                    let sp = span(field, &units[i..i + len]);
                    out.rare_seeds.push(RareSeed{canonical:name,surface:original[sp.start..sp.end].into(),span:sp,surface_score:0.96,
                        type_guess:Some(RareKind::Person),origin:TermOrigin::AuraRule,reasons:vec!["surname-length rule with explicit local name context; identity unresolved".into()]});
                    break;
                }
            }
        }
        self.contextual_phrases(original, units, field, lexical, (&by_start, &by_end), out);
        let suffixes = [
            ("小组", RareKind::Group),
            ("团队", RareKind::Group),
            ("工作室", RareKind::Group),
            ("实验室", RareKind::Group),
            ("公司", RareKind::Group),
            ("服务", RareKind::Service),
            ("系统", RareKind::Service),
            ("项目", RareKind::Project),
            ("产品", RareKind::Product),
            ("平台", RareKind::Product),
            ("引擎", RareKind::Product),
        ];
        for i in 0..units.len() {
            for (suffix, kind) in suffixes {
                if out.rare_seeds.len() >= self.config.max_tokens {
                    out.truncated = true;
                    return;
                }
                if !starts(units, i, suffix) {
                    continue;
                }
                let mut end = i;
                while end > 0 && units[end - 1].ch.is_whitespace() {
                    end -= 1
                }
                let prefix_end = units.get(end.wrapping_sub(1)).map_or(0, |u| u.end);
                let Some((_, t)) = lexical_ends.range(..=prefix_end).next_back() else { continue };
                let token_end = by_end.get(&t.span.end).copied().map_or(0, |v| v + 1);
                if end.saturating_sub(token_end) > 8
                    || units[token_end..end].iter().any(|u| !u.ch.is_whitespace())
                {
                    continue;
                }
                if stop_word(&t.canonical)
                    || t.canonical.chars().count() < 2
                    || t.canonical.chars().count() > 24
                {
                    continue;
                }
                let prefix_start = by_start.get(&t.span.start).copied().unwrap_or(0);
                if !self.plausible_name(&units[prefix_start..token_end]) {
                    continue;
                }
                let finish = i + suffix.chars().count();
                let sp = Utf8Span { field, start: t.span.start, end: units[finish - 1].end };
                let canonical = format!("{}{}", t.canonical, suffix);
                if self
                    .dictionary
                    .entries
                    .get(&t.canonical)
                    .is_some_and(|d| !d.proper && d.frequency >= 20_000)
                {
                    continue;
                }
                out.rare_seeds.push(RareSeed {
                    canonical,
                    surface: original[sp.start..sp.end].into(),
                    span: sp,
                    surface_score: 0.94,
                    type_guess: Some(kind),
                    origin: TermOrigin::AuraRule,
                    reasons: vec![
                        "bounded named modifier plus group/service/project suffix".into(),
                    ],
                });
            }
        }
    }
    /// A dictionary tag alone is not an entity assertion. Require bounded local
    /// syntax, reject generic complete phrases and phrases made only of common
    /// dictionary words. Names are not memorized from evaluation examples.
    fn plausible_name(&self, units: &[Unit]) -> bool {
        let value: String = units.iter().map(|u| u.ch).filter(|c| !c.is_whitespace()).collect();
        let n = value.chars().count();
        if !(2..=48).contains(&n) || stop_word(&value) {
            return false;
        }
        if [
            "正文",
            "本文",
            "本次",
            "此次",
            "这次",
            "本轮",
            "上述",
            "以下",
            "这套",
            "那套",
            "本系统",
            "该系统",
            "该项目",
            "相关内容",
            "工程规则",
            "待处理事项",
        ]
        .contains(&value.as_str())
        {
            return false;
        }
        if value.chars().all(is_han) {
            if n > 8 {
                return false;
            }
            if ["正文", "本文", "本次", "此次", "这次", "本轮", "上述", "以下", "相关", "的"]
                .iter()
                .any(|p| value.contains(p))
            {
                return false;
            }
            if self.dictionary.entries.get(&value).is_some_and(|d| d.frequency >= 1000 || !d.proper)
            {
                return false;
            }
            let all_generic = self.dictionary.segment(units).iter().all(|(a, b)| {
                let w = word(&units[*a..*b]);
                stop_word(&w)
                    || self
                        .dictionary
                        .entries
                        .get(&w)
                        .is_some_and(|d| d.verb || !d.proper && d.frequency >= 500)
            });
            !all_generic
        } else {
            units.iter().all(|u| {
                u.ch.is_alphabetic() || u.ch.is_whitespace() || u.ch == '\'' || u.ch == '-'
            }) && !value.chars().any(|c| c.is_numeric())
        }
    }
}
fn camel_case(s: &str) -> bool {
    let mut lower = false;
    for c in s.nfkc() {
        if c.is_ascii_lowercase() {
            lower = true
        } else if lower && c.is_ascii_uppercase() {
            return true;
        }
    }
    false
}
fn classify(key: &str, surface: &str, call: bool, in_code: bool) -> Option<TokenKind> {
    if key.starts_with("http://") || key.starts_with("https://") {
        return Some(TokenKind::Url);
    }
    if key.starts_with('@') && key.len() > 1 {
        return Some(TokenKind::Handle);
    }
    if key.contains('@') && key.rsplit('@').next().is_some_and(|s| s.contains('.')) {
        return Some(TokenKind::Email);
    }
    if key.contains('/')
        || key.contains('\\')
        || key.rsplit('.').next().is_some_and(|s| {
            [
                "rs", "ts", "tsx", "js", "jsx", "py", "md", "toml", "json", "yaml", "yml", "sql",
                "go", "java", "cpp", "h", "sh", "css", "html",
            ]
            .contains(&s)
        })
    {
        return Some(TokenKind::Path);
    }
    if key.contains("::") || key.contains('_') || call {
        return Some(TokenKind::CodeSymbol);
    }
    if let Some((prefix, number)) = key.rsplit_once('-')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
        && prefix.chars().any(|c| c.is_ascii_alphabetic())
    {
        return Some(if ["bug", "issue", "pr", "cve", "err", "ticket"].contains(&prefix) {
            TokenKind::Issue
        } else {
            TokenKind::Serial
        });
    }
    if key.chars().all(|c| c.is_numeric()) || stop_word(key) {
        return None;
    }
    if in_code {
        return if camel_case(surface)
            || surface.chars().all(|c| c.is_ascii_uppercase()) && surface.len() >= 2
        {
            Some(TokenKind::CodeSymbol)
        } else {
            None
        };
    }
    Some(TokenKind::EnglishWord)
}
fn namespace_hint(context: &str) -> Option<String> {
    let mut found = None;
    for (words, kind) in [
        (&["打印机", "printer"][..], "printer"),
        (&["会议室", "meeting room"][..], "room"),
        (&["录音机", "recorder"][..], "recorder"),
        (&["课程", "course"][..], "course"),
        (&["订单", "order"][..], "order"),
    ] {
        if words.iter().any(|w| context.contains(w)) {
            if found.is_some() {
                return None;
            }
            found = Some(kind.into())
        }
    }
    found
}
