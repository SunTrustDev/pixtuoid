//! Which project a working directory belongs to: its git repository's name, one
//! for the repository and all its worktrees.

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The name of the repository `cwd` is in, else of `cwd` itself.
pub(crate) fn project_at(cwd: &Path) -> Option<Arc<str>> {
    let root = cwd.ancestors().find_map(repository);
    let name = pixtuoid_core::remote::cwd_basename(root.as_deref().unwrap_or(cwd))?;
    Some(Arc::from(name))
}

/// The repository whose checkout `dir` is the top of.
fn repository(dir: &Path) -> Option<PathBuf> {
    let git = dir.join(".git");
    let kind = std::fs::metadata(&git).ok()?;
    if kind.is_dir() {
        return Some(dir.to_owned());
    }
    // A worktree's `.git` is a file naming `<repository>/.git/worktrees/<name>`;
    // a submodule's names `modules/`, and is a repository of its own.
    let link = std::fs::read_to_string(&git).ok()?;
    let to = dir.join(link.strip_prefix("gitdir:")?.trim());
    let of_worktree = (to.parent())
        .filter(|parent| parent.ends_with("worktrees"))
        .and_then(Path::parent)
        .and_then(|git| {
            // A bare repository is its own top.
            if git.ends_with(".git") {
                git.parent()
            } else {
                Some(git)
            }
        });
    Some(of_worktree.unwrap_or(dir).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worktree_and_a_subfolder_belong_to_their_repository() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("app");
        let worktree = root.path().join("app-fix");
        let module = repo.join("vendor");
        let plain = root.path().join("notes");
        for dir in [
            &repo.join(".git"),
            &repo.join("src/deep"),
            &worktree,
            &module,
            &plain,
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let link = repo.join(".git").join("worktrees").join("app-fix");
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", link.display()),
        )
        .unwrap();
        std::fs::write(module.join(".git"), "gitdir: ../.git/modules/vendor\n").unwrap();

        let name = |dir: &Path| project_at(dir).unwrap().to_string();
        assert_eq!(name(&repo), "app");
        assert_eq!(name(&repo.join("src/deep")), "app");
        assert_eq!(name(&worktree), "app");
        assert_eq!(name(&module), "vendor");
        assert_eq!(name(&plain), "notes");
        assert_eq!(project_at(Path::new("")), None);
    }
}
