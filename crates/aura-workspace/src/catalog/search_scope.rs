use super::scan::CatalogEntry;
use aura_domain_common::WorkspacePath;

/// This narrows discovery only. It does not change indexing, permissions, or direct reads.
pub fn project_search_includes(
    path: &WorkspacePath,
    root: &WorkspacePath,
    glob: Option<&str>,
) -> bool {
    fn in_vault(s: &str) -> bool {
        s.split('/').next().is_some_and(|first| first.eq_ignore_ascii_case(".memories"))
    }
    !in_vault(path.as_str())
        || in_vault(root.as_str())
        || glob.is_some_and(|pattern| in_vault(pattern.trim_start_matches("./")))
}

pub(super) fn findable(entry: &CatalogEntry, directory: &WorkspacePath) -> bool {
    super::git_metadata::findable(entry, directory)
        && project_search_includes(&entry.path, directory, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_vault_searches_see_root_notes() {
        let p = |s: &str| WorkspacePath::parse(s).expect("fixture workspace path");
        let root = p(".");
        let file = p(".MEMORIES/a.md");
        for glob in [None, Some("*.md"), Some("**/*.md"), Some(".memories-backup/*")] {
            assert!(!project_search_includes(&file, &root, glob));
        }
        assert!(project_search_includes(&file, &p(".memories"), None));
        assert!(project_search_includes(&file, &root, Some("./.memories/*.md")));
        assert!(project_search_includes(&p("other/.memories/a.md"), &root, None));
        assert!(project_search_includes(&p(".memories-backup/a.md"), &root, None));
    }
}
