//! A delivery is a relationship between an action, an audience and an artifact. These
//! terms are local candidate hints, not aliases added to the Vault or to an embedding.
use super::RecallHit;
use aura_persistence_v2::retrieval::{QUERY_CHARACTER_LIMIT, QueryTerms};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeliveryFocus {
    action: Action,
    object: Object,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Action {
    #[default]
    None,
    Internal,
    External,
    Publish,
    Handoff,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Object {
    #[default]
    General,
    Report,
    Design,
    Software,
    Commercial,
}

const AUDIENCE: &[&str] =
    &["客户", "甲方", "委托方", "业主", "对外", "外发", "client", "customer", "external"];
const PUBLISH: &[&str] = &["发布", "上线", "上架", "publish", "release", "go live"];
const HANDOFF: &[&str] = &["移交", "交接", "交棒", "handoff", "hand off", "handover", "transfer"];
const DRAFT: &[&str] =
    &["内部", "组内", "内测", "草稿", "内审", "internal", "draft only", "preview only"];
const STOP: &[&str] = &[
    "取消",
    "撤销",
    "暂停",
    "暂不",
    "不要发",
    "不用发",
    "不再发",
    "别发",
    "不外发",
    "不交付",
    "不发布",
    "不移交",
    "不交接",
    "cancel",
    "do not send",
    "don't send",
    "do not publish",
    "don't publish",
    "do not hand",
    "no longer",
];
const TRANSFER: &[&str] = &[
    "交给",
    "交付",
    "交件",
    "提交",
    "递交",
    "发给",
    "发送",
    "外发",
    "对外",
    "给客户",
    "给甲方",
    "送给",
    "deliver",
    "send",
    "share",
    "for the client",
    "for a client",
    "client-facing",
];
const DOCUMENT: &[&str] = &[
    "材料",
    "文档",
    "文件",
    "说明",
    "方案",
    "手册",
    "成果",
    "资料",
    "公告",
    "成品",
    "清单",
    "package",
    "document",
    "file",
    "brief",
    "memo",
    "announcement",
    "materials",
];
const CONSTRAINT: &[&str] = &[
    "名称",
    "命名",
    "文件名",
    "标题",
    "前缀",
    "后缀",
    "末行",
    "落款",
    "署名",
    "签名",
    "页眉",
    "页脚",
    "格式",
    "版本号",
    "必须",
    "一律",
    "需要",
    "附上",
    "包含",
    "保留",
    "注明",
    "确认",
    "核对",
    "name",
    "naming",
    "title",
    "prefix",
    "suffix",
    "header",
    "footer",
    "sign-off",
    "signature",
    "format",
    "must",
    "include",
    "require",
    "attach",
    "verify",
    "checklist",
];

fn has(text: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|&pattern| {
        // Embedded English fragments such as "client" in "clientele" are not a role.
        if !pattern.is_ascii() {
            return text.contains(pattern);
        }
        text.match_indices(pattern).any(|(start, part)| {
            !start.checked_sub(1).is_some_and(|at| text.as_bytes()[at].is_ascii_alphanumeric())
                && !text.as_bytes().get(start + part.len()).is_some_and(u8::is_ascii_alphanumeric)
        })
    })
}

fn object(text: &str) -> Object {
    if has(text, &["设计", "原型", "图稿", "样稿", "design", "mockups", "prototype"]) {
        Object::Design
    } else if has(
        text,
        &["软件", "版本", "部署", "构建", "software", "build", "deployment", "changelog"],
    ) {
        Object::Software
    } else if has(text, &["报价", "合同", "发票", "账单", "quote", "invoice", "contract"]) {
        Object::Commercial
    } else if has(
        text,
        &[
            "周报", "月报", "报告", "简报", "汇报", "进展", "总结", "汇总", "report", "summary",
            "update",
        ],
    ) {
        Object::Report
    } else {
        Object::General
    }
}

impl DeliveryFocus {
    /// Only current words may opt into an expansion. A terse continuation can use the
    /// active task. Earlier conversation openers are still available to ordinary search.
    pub fn current<'a>(latest: Option<&str>, task: impl IntoIterator<Item = &'a str>) -> Self {
        let current = latest.unwrap_or_default().trim();
        let words = if matches!(current, "" | "继续" | "接着做" | "下一步" | "continue" | "go on")
        {
            super::association_query(None, task, [])
        } else {
            current.chars().take(QUERY_CHARACTER_LIMIT).collect()
        };
        let text = words.to_ascii_lowercase();
        let object = object(&text);
        let document = object != Object::General || has(&text, DOCUMENT);
        let action = if has(&text, DRAFT)
            || (has(&text, STOP)
                && (has(&text, AUDIENCE)
                    || has(&text, TRANSFER)
                    || has(&text, PUBLISH)
                    || has(&text, HANDOFF)))
        {
            Action::Internal
        } else if !document {
            Action::None
        } else if has(&text, AUDIENCE)
            && (has(&text, TRANSFER)
                || has(
                    &text,
                    &[
                        "整理", "准备", "生成", "制作", "撰写", "prepare", "create", "write",
                        "draft",
                    ],
                ))
        {
            Action::External
        } else if has(&text, HANDOFF) {
            Action::Handoff
        } else if has(&text, PUBLISH) {
            Action::Publish
        } else {
            Action::None
        };
        Self { action, object }
    }

    /// A task-specific check, without fetching notes or inferring that a rule exists.
    pub fn needs_delivery_check(self) -> bool {
        matches!(self.action, Action::External | Action::Handoff | Action::Publish)
    }

    pub(super) fn terms(self, query: &str) -> Option<QueryTerms> {
        let hints = match self.action {
            Action::External => {
                "甲方 对外 交件 外发 客户 委托方 client customer external 交给 材料 命名 落款"
            }
            Action::Handoff => "移交 交接 handoff handover transfer transferring 清单 附件",
            Action::Publish => "发布 上线 上架 publish release 版本 公告 核对",
            _ => return None,
        };
        let remaining = QUERY_CHARACTER_LIMIT.saturating_sub(query.chars().count() + 1);
        (remaining >= hints.chars().count()).then(|| QueryTerms::new(hints))
    }

    pub fn accepts(self, hit: &RecallHit) -> bool {
        self.compatible(&hit.note.title, &hit.note.excerpt)
    }

    pub(super) fn compatible(self, title: &str, excerpt: &str) -> bool {
        if self.action == Action::None {
            return true;
        }
        self.compatible_text(&format!("{title}\n{excerpt}").to_ascii_lowercase())
    }

    fn compatible_text(self, text: &str) -> bool {
        if self.action == Action::Internal {
            return has(text, DRAFT)
                || (!has(text, AUDIENCE) && !has(text, HANDOFF) && !has(text, PUBLISH));
        }
        let subject = object(text);
        if subject != Object::General && self.object != Object::General && self.object != subject {
            return false;
        }
        if has(text, DRAFT) && !self.covers(text) {
            return false;
        }
        self.action != Action::External
            || !has(text, AUDIENCE)
            || has(text, DOCUMENT)
            || has(text, TRANSFER)
            || subject != Object::General
    }

    /// Direct subject evidence can establish the requested delivery format without naming
    /// the recipient. A note found only by expansion must also identify the intended role.
    pub(super) fn direct_rule(self, title: &str, excerpt: &str) -> bool {
        let text = format!("{title}\n{excerpt}").to_ascii_lowercase();
        self.covers(&text)
            || (self.action == Action::External
                && has(&text, TRANSFER)
                && has(&text, CONSTRAINT)
                && (has(&text, DOCUMENT) || object(&text) != Object::General))
    }

    /// When a verified delivery constraint is available, keep directly named sources and
    /// matching requirements ahead of it. Incidental matches on the action alone are noise.
    pub(super) fn supports_rule(self, query: &str, title: &str, path: &str, excerpt: &str) -> bool {
        let query = query.to_ascii_lowercase();
        query.contains(&path.to_ascii_lowercase())
            || (title.chars().count() >= 2 && query.contains(&title.to_ascii_lowercase()))
            || self.direct_rule(title, excerpt)
            || (self.object != Object::General
                && object(&format!("{title}\n{excerpt}").to_ascii_lowercase()) == self.object
                && has(&excerpt.to_ascii_lowercase(), CONSTRAINT))
    }

    fn covers(self, text: &str) -> bool {
        let action = match self.action {
            Action::External => has(text, AUDIENCE),
            Action::Handoff => has(text, HANDOFF),
            Action::Publish => has(text, PUBLISH),
            _ => false,
        };
        action
            && has(text, CONSTRAINT)
            && (object(text) != Object::General || has(text, DOCUMENT) || has(text, TRANSFER))
    }

    pub(super) fn evidence(self, title: &str, excerpt: &str) -> Option<u8> {
        let text = format!("{title}\n{excerpt}").to_ascii_lowercase();
        if !self.covers(&text) || !self.compatible_text(&text) {
            return None;
        }
        let same_object = self.object != Object::General && self.object == object(&text);
        Some(2 * u8::from(same_object) + u8::from(has(&text, TRANSFER)))
    }
}

/// The index narrows terms to those seen in each Vault. When that leaves one incidental
/// body fragment, it used to be given the exact-match bonus of a standalone keyword.
pub(super) fn strong_literal(query: &str, selected: &QueryTerms, title: &str, path: &str) -> bool {
    let Some(word) = selected.only_word() else { return true };
    if query.trim().eq_ignore_ascii_case(word) || word.chars().any(|ch| ch.is_ascii_digit()) {
        return true;
    }
    if word.is_ascii() {
        if matches!(
            word,
            "is" | "on"
                | "in"
                | "an"
                | "and"
                | "for"
                | "of"
                | "to"
                | "how"
                | "do"
                | "as"
                | "it"
                | "are"
                | "can"
                | "be"
                | "at"
                | "has"
                | "or"
                | "by"
        ) {
            return false;
        }
        return word.len() > 4
            || query.split_whitespace().take(3).count() < 3
            || title.to_ascii_lowercase().contains(word)
            || path.to_ascii_lowercase().contains(word);
    }
    if word.chars().count() != 2 || query.chars().take(7).count() < 7 {
        return true;
    }
    !word.starts_with('的')
        && !word.ends_with('的')
        && !matches!(
            word,
            "一个"
                | "一份"
                | "一条"
                | "一种"
                | "一张"
                | "两个"
                | "怎么"
                | "如何"
                | "什么"
                | "需要"
                | "可以"
                | "使用"
                | "时候"
                | "哪些"
                | "哪种"
                | "有何"
                | "以后"
                | "是否"
                | "原因"
                | "还是"
                | "意思"
                | "说明"
        )
}
