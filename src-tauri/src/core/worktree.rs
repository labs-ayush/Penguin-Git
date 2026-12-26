use std::path::Path;

use serde::{Deserialize, Serialize};

use super::exec::{run_git, GitError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeInfo {
    pub path: String,
    pub head: String,
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: bool,
    pub prunable: bool,
    pub is_primary: bool,
}

/// Parses `git worktree list --porcelain` output into structured records.
///
/// The first entry emitted by git is always the primary working tree.
pub fn parse_worktree_porcelain(output: &str) -> Vec<WorktreeInfo> {
    let mut worktrees = Vec::new();
    let mut current: Option<WorktreeInfo> = None;

    let finish = |item: Option<WorktreeInfo>, out: &mut Vec<WorktreeInfo>| {
        if let Some(mut wt) = item {
            wt.is_primary = out.is_empty();
            out.push(wt);
        }
    };

    for line in output.lines() {
        if line.trim().is_empty() {
            finish(current.take(), &mut worktrees);
            continue;
        }

        if let Some(path) = line.strip_prefix("worktree ") {
            finish(current.take(), &mut worktrees);
            current = Some(WorktreeInfo {
                path: path.to_string(),
                head: String::new(),
                branch: None,
                detached: false,
                bare: false,
                locked: false,
                prunable: false,
                is_primary: false,
            });
        } else if let Some(wt) = current.as_mut() {
            if let Some(head) = line.strip_prefix("HEAD ") {
                wt.head = head.trim().to_string();
            } else if let Some(branch_ref) = line.strip_prefix("branch ") {
                let name = branch_ref
                    .trim()
                    .strip_prefix("refs/heads/")
                    .unwrap_or_else(|| branch_ref.trim());
                wt.branch = Some(name.to_string());
            } else if line == "detached" {
                wt.detached = true;
            } else if line == "bare" {
                wt.bare = true;
            } else if line == "locked" || line.starts_with("locked ") {
                wt.locked = true;
            } else if line == "prunable" || line.starts_with("prunable ") {
                wt.prunable = true;
            }
        }
    }

    finish(current.take(), &mut worktrees);
    worktrees
}

fn validate_ref_arg(value: &str, label: &str) -> Result<(), GitError> {
    if value.trim().is_empty() {
        return Err(GitError::ValidationError(format!(
            "{label} cannot be empty"
        )));
    }
    if value.starts_with('-') {
        return Err(GitError::ValidationError(format!(
            "{label} cannot start with '-'"
        )));
    }
    Ok(())
}

/// Lists all worktrees associated with `repo_path`.
pub fn list_worktrees(repo_path: &Path) -> Result<Vec<WorktreeInfo>, GitError> {
    let output = run_git(repo_path, &["worktree", "list", "--porcelain"])?;
    Ok(parse_worktree_porcelain(&output))
}

/// Adds a new linked worktree at `worktree_path` for `branch`.
///
/// When `create_branch` is true, creates a new branch with `-b <branch>`.
pub fn add_worktree(
    primary_path: &Path,
    worktree_path: &Path,
    branch: &str,
    create_branch: bool,
) -> Result<WorktreeInfo, GitError> {
    let path_str = worktree_path.to_str().ok_or_else(|| {
        GitError::ValidationError("worktree path must be valid UTF-8".to_string())
    })?;
    validate_ref_arg(path_str, "worktree path")?;
    validate_ref_arg(branch, "branch name")?;

    if create_branch {
        run_git(primary_path, &["worktree", "add", "-b", branch, path_str])?;
    } else {
        run_git(primary_path, &["worktree", "add", path_str, branch])?;
    }

    let canonical = std::fs::canonicalize(worktree_path).ok();
    let worktrees = list_worktrees(primary_path)?;
    worktrees
        .into_iter()
        .find(|wt| {
            wt.path == path_str
                || canonical
                    .as_ref()
                    .and_then(|c| std::fs::canonicalize(&wt.path).ok().map(|p| p == *c))
                    .unwrap_or(false)
        })
        .ok_or_else(|| {
            GitError::ValidationError("created worktree was not found in git worktree list".into())
        })
}

/// Removes a linked worktree at `worktree_path`.
pub fn remove_worktree(
    primary_path: &Path,
    worktree_path: &Path,
    force: bool,
) -> Result<(), GitError> {
    let path_str = worktree_path.to_str().ok_or_else(|| {
        GitError::ValidationError("worktree path must be valid UTF-8".to_string())
    })?;
    validate_ref_arg(path_str, "worktree path")?;

    if force {
        run_git(primary_path, &["worktree", "remove", "--force", path_str])?;
    } else {
        run_git(primary_path, &["worktree", "remove", path_str])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_support::FixtureRepo;

    #[test]
    fn parses_porcelain_output_with_primary_branch_detached_and_flags() {
        let sample = "\
worktree /repos/main app
HEAD 1111111111111111111111111111111111111111
branch refs/heads/main

worktree /repos/wt-feature
HEAD 2222222222222222222222222222222222222222
branch refs/heads/feature/login
locked working on it

worktree /repos/wt-detached
HEAD 3333333333333333333333333333333333333333
detached
prunable gitdir file points to non-existent location
";
        let parsed = parse_worktree_porcelain(sample);
        assert_eq!(parsed.len(), 3);

        assert_eq!(parsed[0].path, "/repos/main app");
        assert_eq!(parsed[0].branch.as_deref(), Some("main"));
        assert!(parsed[0].is_primary);
        assert!(!parsed[0].detached);

        assert_eq!(parsed[1].path, "/repos/wt-feature");
        assert_eq!(parsed[1].branch.as_deref(), Some("feature/login"));
        assert!(!parsed[1].is_primary);
        assert!(parsed[1].locked);
        assert!(!parsed[1].prunable);

        assert_eq!(parsed[2].path, "/repos/wt-detached");
        assert_eq!(parsed[2].branch, None);
        assert!(parsed[2].detached);
        assert!(parsed[2].prunable);
    }

    #[test]
    fn list_add_and_remove_worktrees_on_real_repo() {
        let repo = FixtureRepo::new();
        repo.commit_file("README.md", "hello\n", "initial");

        let initial = list_worktrees(repo.path()).expect("list initial");
        assert_eq!(initial.len(), 1);
        assert!(initial[0].is_primary);

        let wt_parent = tempfile::tempdir().expect("tempdir");
        let wt_path = wt_parent.path().join("feat-wt");

        let added = add_worktree(repo.path(), &wt_path, "feat/wt-test", true)
            .expect("add worktree with new branch");
        assert_eq!(added.branch.as_deref(), Some("feat/wt-test"));
        assert!(!added.is_primary);
        assert!(wt_path.exists());

        let after_add = list_worktrees(repo.path()).expect("list after add");
        assert_eq!(after_add.len(), 2);

        remove_worktree(repo.path(), &wt_path, false).expect("remove worktree");
        let after_remove = list_worktrees(repo.path()).expect("list after remove");
        assert_eq!(after_remove.len(), 1);
    }

    #[test]
    fn rejects_flag_like_arguments_and_empty_values() {
        let repo = FixtureRepo::new();
        repo.commit_file("a.txt", "a\n", "initial");

        assert!(add_worktree(repo.path(), Path::new("-b"), "main", false).is_err());
        assert!(add_worktree(repo.path(), Path::new("/tmp/wt-bad"), "--detach", false).is_err());
        assert!(add_worktree(repo.path(), Path::new(""), "main", false).is_err());
        assert!(remove_worktree(repo.path(), Path::new("--force"), false).is_err());
    }
}
