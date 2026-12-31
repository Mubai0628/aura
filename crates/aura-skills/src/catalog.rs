//! Finding Skill folders under one root: `<root>/<skill>/SKILL.md`, or one level deeper in a
//! category folder (`<root>/<category>/<skill>/SKILL.md`). A linked folder is reported and never
//! followed unless its canonical target stays strictly inside an explicitly allowed root; names
//! starting with `.` are Aura's own staging and are skipped.
use crate::hash_cache::FileHashCache;
use crate::package::{SKILL_FILE, SkillPackage, SkillPackageError, reparse_point, scan_skill};
use std::path::{Component, Path, PathBuf};

/// Skill folders read per root; the rest are listed as not read.
pub const MAX_SKILLS_PER_ROOT: usize = 200;

#[derive(Clone, Debug)]
pub struct FoundSkill {
    /// Relative to the root, `/`-separated.
    pub relative: String,
    pub directory: PathBuf,
    /// Canonical target folder scanned when available; `None` when scanning failed.
    pub canonical_root: Option<PathBuf>,
    /// True when `directory` itself is a symlink or junction.
    pub linked: bool,
    pub scanned: Result<SkillPackage, SkillPackageError>,
}

impl FoundSkill {
    #[must_use]
    pub fn resolved_directory(&self) -> &Path {
        self.canonical_root.as_deref().unwrap_or(&self.directory)
    }
}

fn children(directory: &Path) -> Vec<(String, PathBuf, bool)> {
    let Ok(entries) = std::fs::read_dir(directory) else { return Vec::new() };
    let mut found: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let metadata = std::fs::symlink_metadata(entry.path()).ok()?;
            let linked = reparse_point(&metadata);
            (!name.starts_with('.') && (metadata.is_dir() || linked))
                .then(|| (name, entry.path(), linked))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

fn has_skill_file(directory: &Path) -> bool {
    std::fs::symlink_metadata(directory.join(SKILL_FILE))
        .is_ok_and(|m| m.is_file() || reparse_point(&m))
}

fn component_eq(a: Component<'_>, b: Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    } else {
        a == b
    }
}

fn same_canonical_path(a: &Path, b: &Path) -> bool {
    let (mut ca, mut cb) = (a.components(), b.components());
    loop {
        match (ca.next(), cb.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if component_eq(x, y) => {}
            _ => return false,
        }
    }
}

/// True when `target` is strictly a descendant of `ancestor` (component-wise, case-insensitive on Windows).
fn is_strict_descendant(target: &Path, ancestor: &Path) -> bool {
    let mut ct = target.components();
    for ca in ancestor.components() {
        let Some(x) = ct.next() else { return false };
        if !component_eq(x, ca) {
            return false;
        }
    }
    ct.next().is_some()
}

/// True when `target` is equal to or a descendant of `ancestor`.
pub fn is_same_or_descendant(target: &Path, ancestor: &Path) -> bool {
    same_canonical_path(target, ancestor) || is_strict_descendant(target, ancestor)
}

fn safe_link_target(
    link_path: &Path,
    scan_root_canonical: Option<&Path>,
    allowed_roots: &[PathBuf],
) -> Option<PathBuf> {
    if allowed_roots.is_empty() {
        return None;
    }
    let target = std::fs::canonicalize(link_path).ok()?;
    if !target.is_dir() {
        return None;
    }
    // Reject cycles pointing to the scan root itself or any of its ancestors.
    if let Some(sr) = scan_root_canonical
        && (same_canonical_path(&target, sr) || is_strict_descendant(sr, &target))
    {
        return None;
    }
    allowed_roots.iter().any(|allowed| is_strict_descendant(&target, allowed)).then_some(target)
}

/// Whether `base/relative` can be read as a Skill root.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RootStatus {
    Missing,
    /// A folder on the way is a link or mount point; nothing under it is read.
    Linked,
    Ready,
}

/// Checks every folder from `base` down to `base/relative` (`/`-separated) is a real folder,
/// so a linked `.agents` never turns files elsewhere into Skills.
pub fn root_status(base: &Path, relative: &str) -> RootStatus {
    let mut directory = base.to_path_buf();
    for part in relative.split('/') {
        directory.push(part);
        match std::fs::symlink_metadata(&directory) {
            Ok(metadata) if reparse_point(&metadata) => return RootStatus::Linked,
            Ok(metadata) if metadata.is_dir() => {}
            _ => return RootStatus::Missing,
        }
    }
    RootStatus::Ready
}

/// Every Skill folder under `root`, in name order. Links are never followed.
pub fn scan_root(root: &Path, cache: &FileHashCache) -> Vec<FoundSkill> {
    scan_root_with_link_roots(root, cache, &[])
}

/// Every Skill folder under `root`, in name order. When `allowed_link_roots` is non-empty,
/// directory symlinks/junctions whose canonical target stays strictly inside one of those roots
/// (and does not form a cycle) are followed and scanned; all other links are reported as
/// [`SkillPackageError::Linked`].
pub fn scan_root_with_link_roots(
    root: &Path,
    cache: &FileHashCache,
    allowed_link_roots: &[PathBuf],
) -> Vec<FoundSkill> {
    let scan_root_canonical = std::fs::canonicalize(root).ok();
    let allowed_canonical: Vec<PathBuf> =
        allowed_link_roots.iter().filter_map(|p| std::fs::canonicalize(p).ok()).collect();
    let mut candidates: Vec<(String, PathBuf, bool)> = Vec::new();
    for (name, path, linked) in children(root) {
        if linked || has_skill_file(&path) {
            candidates.push((name, path, linked));
            continue;
        }
        for (child, nested, linked) in children(&path) {
            if linked || has_skill_file(&nested) {
                candidates.push((format!("{name}/{child}"), nested, linked));
            }
        }
    }
    candidates
        .into_iter()
        .enumerate()
        .map(|(index, (relative, directory, linked))| {
            if index >= MAX_SKILLS_PER_ROOT && !linked {
                return FoundSkill {
                    relative,
                    directory,
                    canonical_root: None,
                    linked,
                    scanned: Err(SkillPackageError::Io(format!(
                        "超过 {MAX_SKILLS_PER_ROOT} 个 Skill，未读取"
                    ))),
                };
            }
            if linked {
                let Some(target) = safe_link_target(
                    &directory,
                    scan_root_canonical.as_deref(),
                    &allowed_canonical,
                ) else {
                    return FoundSkill {
                        relative: relative.clone(),
                        directory,
                        canonical_root: None,
                        linked: true,
                        scanned: Err(SkillPackageError::Linked(relative)),
                    };
                };
                if !has_skill_file(&target) {
                    return FoundSkill {
                        relative: relative.clone(),
                        directory,
                        canonical_root: None,
                        linked: true,
                        scanned: Err(SkillPackageError::Linked(relative)),
                    };
                }
                if index >= MAX_SKILLS_PER_ROOT {
                    return FoundSkill {
                        relative,
                        directory,
                        canonical_root: None,
                        linked: true,
                        scanned: Err(SkillPackageError::Io(format!(
                            "超过 {MAX_SKILLS_PER_ROOT} 个 Skill，未读取"
                        ))),
                    };
                }
                let scanned = scan_skill(&target, cache);
                let canonical_root = scanned.is_ok().then_some(target);
                return FoundSkill { relative, directory, canonical_root, linked: true, scanned };
            }
            let scanned = scan_skill(&directory, cache);
            let canonical_root =
                scanned.is_ok().then(|| std::fs::canonicalize(&directory).ok()).flatten();
            FoundSkill { relative, directory, canonical_root, linked: false, scanned }
        })
        .collect()
}
