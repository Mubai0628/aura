//! A7 optional classification: explicit fixed directories, rule/prototype margin,
//! deterministic safe filename. Never silently moves an existing note.
use crate::clustering::cosine;
use std::collections::BTreeSet;
#[derive(Clone, Copy, Debug)]
pub enum VaultKind {
    Global,
    Project,
}
#[derive(Clone, Debug)]
pub struct CategoryPrototype {
    pub category: String,
    pub space_id: String,
    pub vector: Vec<f32>,
}
#[derive(Clone, Debug)]
pub struct Placement {
    pub category: String,
    pub filename: String,
    pub uncertain: bool,
    pub score: f64,
    pub reason: &'static str,
}
pub fn classify(
    kind: VaultKind,
    title: &str,
    body: &str,
    vector: Option<(&str, &[f32])>,
    prototypes: &[CategoryPrototype],
    used: &BTreeSet<String>,
) -> Placement {
    let allowed: &[&str] = match kind {
        VaultKind::Global => &["user", "environment", "experience", "rules"],
        VaultKind::Project => &[
            "architecture",
            "conventions",
            "decisions",
            "build",
            "commands",
            "modules",
            "known-issues",
            "experience",
            "rules",
        ],
    };
    let raw = format!("{title}\n{body}").to_lowercase();
    let mut scores = Vec::new();
    for &cat in allowed {
        let hints: &[&str] = match cat {
            "user" => &["我喜欢", "我偏好", "偏好", "i prefer", "my preference"],
            "environment" => &["操作系统", "显卡", "内存", "windows", "linux", "环境变量"],
            "architecture" => &["架构", "架构设计", "architecture", "dependency graph"],
            "conventions" => &["命名规范", "编码规范", "code style", "naming convention"],
            "decisions" => &["决定采用", "决策", "we decided", "decision"],
            "build" => &["构建", "编译", "cargo build", "build pipeline"],
            "commands" => &["命令", "执行命令", "command", "运行脚本"],
            "modules" => &["模块职责", "模块接口", "module interface", "module"],
            "known-issues" => &["已知问题", "报错", "错误码", "known issue", "bug"],
            "rules" => &["必须", "禁止", "不得", "must not", "always require"],
            _ => &["经验", "复盘", "lesson learned", "经验总结"],
        };
        let hits = hints.iter().filter(|h| raw.contains(**h)).count();
        let rule = if hits == 0 { 0.0 } else { (0.70 + 0.08 * (hits - 1) as f64).min(0.94) };
        let sem = vector
            .and_then(|(space, v)| {
                prototypes
                    .iter()
                    .take(64)
                    .find(|p| p.category == cat && p.space_id == space && !space.is_empty())
                    .and_then(|p| {
                        if v.len() <= 8192 && p.vector.len() <= 8192 {
                            cosine(v, &p.vector)
                        } else {
                            None
                        }
                    })
            })
            .unwrap_or(0.)
            .max(0.);
        scores.push((cat, rule.max(sem), hits));
    }
    scores.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    let (best, s, hits) = scores[0];
    let margin = s - scores.get(1).map_or(0., |x| x.1);
    let accepted = s >= 0.68 && margin >= 0.08;
    let category = if accepted { best } else { "experience" };
    let filename = filename(title, used);
    Placement {
        category: category.into(),
        filename,
        uncertain: !accepted,
        score: s,
        reason: if !accepted {
            "fallback_low_confidence_or_margin"
        } else if hits > 0 {
            "fixed_directory_rule"
        } else {
            "experimental_same_space_prototype"
        },
    }
}

pub fn filename(title: &str, used: &BTreeSet<String>) -> String {
    let mut slug = String::new();
    for c in title.trim().trim_start_matches('#').trim().chars() {
        if slug.len() + c.len_utf8() > 200 {
            break;
        }
        if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            slug.push('-')
        } else {
            slug.push(c)
        }
        if slug.chars().count() >= 72 {
            break;
        }
    }
    let slug = slug.trim_matches(|c: char| c == '.' || c == ' ' || c == '-').to_string();
    let mut slug = if slug.is_empty() { "memory".into() } else { slug };
    let stem = slug.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
    {
        slug = format!("memory-{slug}");
    }
    // The adapter still uses create_new/its transaction to resolve races.
    let used_folded: BTreeSet<_> = used.iter().map(|s| s.to_lowercase()).collect();
    let mut file = format!("{slug}.md");
    let mut suffix = 2;
    while used_folded.contains(&file.to_lowercase()) {
        file = format!("{slug}-{suffix}.md");
        suffix += 1;
    }
    file
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserved_name_and_collision() {
        let used = BTreeSet::from(["memory-con.md".into()]);
        let p = classify(VaultKind::Global, "CON", "", None, &[], &used);
        assert_eq!(p.filename, "memory-CON-2.md");
        assert_eq!(p.category, "experience");
        assert!(p.uncertain);
    }
    #[test]
    fn forbidden_reserved_directories_not_returned() {
        let p = classify(
            VaultKind::Project,
            "../events/recent",
            "archive views events",
            None,
            &[],
            &BTreeSet::new(),
        );
        assert!(!["events", "archive", "views"].contains(&p.category.as_str()));
        assert!(!p.filename.contains('/'));
    }
    #[test]
    fn existing_case_and_embedding_space_are_checked() {
        let used = BTreeSet::from(["Alpha.MD".into()]);
        let ps = vec![CategoryPrototype {
            category: "rules".into(),
            space_id: "wrong".into(),
            vector: vec![1., 0.],
        }];
        let p = classify(VaultKind::Global, "alpha", "", Some(("right", &[1., 0.])), &ps, &used);
        assert_eq!(p.filename, "alpha-2.md");
        assert_eq!(p.category, "experience");
    }
}
