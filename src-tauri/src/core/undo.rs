use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::core::exec::{run_git, GitError};
use crate::core::merge_state::{detect_operation_state, OperationKind};

static NEXT_ACTION_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
pub enum ActionType {
    Commit {
        previous_head: String,
    },
    BranchDelete {
        branch_name: String,
        target_hash: String,
    },
    Merge {
        previous_head: String,
        target_ref: String,
    },
    StashPop {
        stash_name: String,
        /// Hash of the stash entry that was popped. Lets undo tell whether git
        /// actually removed the entry; empty for snapshots journaled before
        /// this field existed.
        #[serde(default)]
        stash_hash: String,
    },
    Checkout {
        previous_ref: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionSnapshot {
    pub id: u64,
    pub timestamp: u64,
    pub description: String,
    pub action_type: ActionType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undone_ref: Option<String>,
}

#[derive(Debug, Default)]
pub struct ActionJournal {
    history: Mutex<Vec<ActionSnapshot>>,
    redo_stack: Mutex<Vec<ActionSnapshot>>,
}

impl ActionJournal {
    pub fn new() -> Self {
        Self {
            history: Mutex::new(Vec::new()),
            redo_stack: Mutex::new(Vec::new()),
        }
    }

    /// Captures and registers a pre-image snapshot BEFORE a mutating command executes.
    pub fn record(&self, action_type: ActionType, description: impl Into<String>) -> u64 {
        let id = NEXT_ACTION_ID.fetch_add(1, Ordering::SeqCst);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let snapshot = ActionSnapshot {
            id,
            timestamp,
            description: description.into(),
            action_type,
            undone_ref: None,
        };

        let mut lock = self.history.lock().unwrap();
        lock.push(snapshot);

        let mut redo_lock = self.redo_stack.lock().unwrap();
        redo_lock.clear();

        id
    }

    /// Reverts the latest recorded action following the exact mapping table.
    pub fn undo_latest(&self, cwd: &Path) -> Result<ActionSnapshot, GitError> {
        let mut snapshot = {
            let mut lock = self.history.lock().unwrap();
            lock.pop().ok_or_else(|| GitError::CommandFailed {
                exit_code: None,
                stderr: "No action available to undo in action journal".into(),
            })?
        };

        match &snapshot.action_type {
            ActionType::Commit { .. } => {
                let current_head = run_git(cwd, &["rev-parse", "HEAD"])
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                snapshot.undone_ref = Some(current_head);

                // commit -> git reset --soft HEAD~1
                run_git(cwd, &["reset", "--soft", "HEAD~1"])?;
            }
            ActionType::BranchDelete {
                branch_name,
                target_hash,
            } => {
                // branch delete -> recreate branch at journaled pre-delete commit hash
                run_git(cwd, &["branch", branch_name, target_hash])?;
            }
            ActionType::Merge { previous_head, .. } => {
                // Check if currently mid-merge vs completed merge
                let state = detect_operation_state(cwd);
                if state.kind == Some(OperationKind::Merge) {
                    // Mid-merge -> git merge --abort
                    run_git(cwd, &["merge", "--abort"])?;
                } else {
                    // Completed merge -> move back to the pre-merge commit.
                    //
                    // `--keep` rather than `--hard`: it carries uncommitted
                    // work across the reset and refuses (instead of silently
                    // discarding it) when a local change touches a file the
                    // merge also changed. The journaled pre-merge HEAD is used
                    // instead of ORIG_HEAD, which any later reset, rebase or
                    // pull can overwrite.
                    let target = if previous_head.is_empty() {
                        "ORIG_HEAD".to_string()
                    } else {
                        previous_head.clone()
                    };
                    if let Err(err) = run_git(cwd, &["reset", "--keep", &target]) {
                        self.history.lock().unwrap().push(snapshot);
                        return Err(err);
                    }
                }
            }
            ActionType::StashPop { stash_hash, .. } => {
                let stash_hash = stash_hash.clone();
                // If the popped entry is still on the stack, git kept it (a pop
                // that stopped on conflicts does that). Re-stashing the tree
                // now would leave two copies of the same work, so refuse.
                if !stash_hash.is_empty() && stash_still_present(cwd, &stash_hash) {
                    self.history.lock().unwrap().push(snapshot);
                    return Err(GitError::CommandFailed {
                        exit_code: None,
                        stderr: "Cannot undo stash pop: the stash entry is still on the stack \
                                 (the pop did not complete). Resolve or reset the working tree instead."
                            .into(),
                    });
                }
                // stash pop -> re-stash working tree changes (best effort)
                let _ = run_git(
                    cwd,
                    &[
                        "stash",
                        "push",
                        "-m",
                        &format!("Undo stash pop ({})", snapshot.id),
                    ],
                );
            }
            ActionType::Checkout { previous_ref } => {
                let target_ref = current_ref_for_journal(cwd);
                // The branch we came from may have been deleted since. Checking
                // out a missing ref fails with a confusing pathspec error and
                // used to drop the journal entry on the floor, so check first.
                let previous_ref = previous_ref.clone();
                if !ref_exists(cwd, &previous_ref) {
                    self.history.lock().unwrap().push(snapshot);
                    return Err(GitError::CommandFailed {
                        exit_code: None,
                        stderr: format!(
                            "Cannot undo checkout: '{previous_ref}' no longer exists (it may have been deleted)."
                        ),
                    });
                }
                snapshot.undone_ref = Some(target_ref);

                // checkout/branch-switch -> checkout back to previous branch/commit
                run_git(cwd, &["checkout", &previous_ref])?;
            }
        }

        let mut redo_lock = self.redo_stack.lock().unwrap();
        redo_lock.push(snapshot.clone());

        Ok(snapshot)
    }

    /// Re-applies the latest undone action from the redo stack.
    pub fn redo_latest(&self, cwd: &Path) -> Result<ActionSnapshot, GitError> {
        let snapshot = {
            let mut lock = self.redo_stack.lock().unwrap();
            lock.pop().ok_or_else(|| GitError::CommandFailed {
                exit_code: None,
                stderr: "No action available to redo in action journal".into(),
            })?
        };

        match &snapshot.action_type {
            ActionType::Commit { .. } => {
                if let Some(target_hash) = &snapshot.undone_ref {
                    run_git(cwd, &["reset", "--soft", target_hash])?;
                } else {
                    return Err(GitError::CommandFailed {
                        exit_code: None,
                        stderr: "Cannot redo commit: missing target commit hash".into(),
                    });
                }
            }
            ActionType::BranchDelete { branch_name, .. } => {
                run_git(cwd, &["branch", "-D", branch_name])?;
            }
            ActionType::Merge { target_ref, .. } => {
                run_git(cwd, &["merge", target_ref])?;
            }
            ActionType::StashPop { .. } => {
                run_git(cwd, &["stash", "pop"])?;
            }
            ActionType::Checkout { .. } => {
                if let Some(target_ref) = &snapshot.undone_ref {
                    run_git(cwd, &["checkout", target_ref])?;
                } else {
                    return Err(GitError::CommandFailed {
                        exit_code: None,
                        stderr: "Cannot redo checkout: missing target ref".into(),
                    });
                }
            }
        }

        let mut history_lock = self.history.lock().unwrap();
        history_lock.push(snapshot.clone());

        Ok(snapshot)
    }

    pub fn get_history(&self) -> Vec<ActionSnapshot> {
        let lock = self.history.lock().unwrap();
        lock.clone()
    }

    pub fn get_redo_history(&self) -> Vec<ActionSnapshot> {
        let lock = self.redo_stack.lock().unwrap();
        lock.clone()
    }

    pub fn clear(&self) {
        let mut lock = self.history.lock().unwrap();
        lock.clear();
        let mut redo_lock = self.redo_stack.lock().unwrap();
        redo_lock.clear();
    }
}

/// The ref to journal as "where HEAD was": the branch name, or the commit hash
/// when HEAD is detached (where `--abbrev-ref` would only say `HEAD`, and
/// checking out `HEAD` later would go nowhere).
pub fn current_ref_for_journal(cwd: &Path) -> String {
    let name = run_git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"])
        .unwrap_or_default()
        .trim()
        .to_string();
    if name == "HEAD" {
        run_git(cwd, &["rev-parse", "HEAD"])
            .unwrap_or_default()
            .trim()
            .to_string()
    } else {
        name
    }
}

/// True if `reference` resolves to a commit.
fn ref_exists(cwd: &Path, reference: &str) -> bool {
    if reference.is_empty() || reference.starts_with('-') {
        return false;
    }
    run_git(
        cwd,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
    )
    .is_ok()
}

/// True if a stash entry with `hash` is still on the stash stack.
fn stash_still_present(cwd: &Path, hash: &str) -> bool {
    run_git(cwd, &["stash", "list", "--format=%H"])
        .map(|out| out.lines().any(|line| line.trim() == hash))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_support::FixtureRepo;

    #[test]
    fn undo_commit_soft_resets_head() {
        let repo = FixtureRepo::new();
        let head1 = repo.commit("a.txt", "1\n", "initial");
        let journal = ActionJournal::new();

        journal.record(
            ActionType::Commit {
                previous_head: head1.clone(),
            },
            "Commit new feature",
        );
        repo.commit("b.txt", "2\n", "second commit");

        assert_ne!(repo.git(&["rev-parse", "HEAD"]).trim(), head1);

        let undone = journal.undo_latest(repo.path()).expect("undo commit");
        assert!(undone.id > 0);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), head1);
    }

    #[test]
    fn undo_branch_delete_recreates_branch_at_commit() {
        let repo = FixtureRepo::new();
        let head = repo.commit("a.txt", "1\n", "initial");
        repo.git(&["branch", "feature"]);

        let journal = ActionJournal::new();
        journal.record(
            ActionType::BranchDelete {
                branch_name: "feature".into(),
                target_hash: head.clone(),
            },
            "Delete branch feature",
        );

        repo.git(&["branch", "-D", "feature"]);
        assert!(!repo.git(&["branch", "--list"]).contains("feature"));

        journal
            .undo_latest(repo.path())
            .expect("undo branch delete");
        assert!(repo.git(&["branch", "--list"]).contains("feature"));
    }

    #[test]
    fn undo_completed_merge_resets_hard_orig_head() {
        let repo = FixtureRepo::new();
        let head1 = repo.commit("a.txt", "1\n", "initial");
        repo.git(&["branch", "feature"]);
        repo.commit("b.txt", "2\n", "main commit");
        repo.git(&["checkout", "feature"]);
        repo.commit("c.txt", "3\n", "feature commit");
        repo.git(&["checkout", "main"]);

        let journal = ActionJournal::new();
        journal.record(
            ActionType::Merge {
                previous_head: repo.git(&["rev-parse", "HEAD"]).trim().into(),
                target_ref: "feature".into(),
            },
            "Merge feature into main",
        );

        repo.git(&["merge", "feature", "--no-ff", "-m", "Merge commit"]);
        let merge_head = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
        assert_ne!(merge_head, head1);

        journal
            .undo_latest(repo.path())
            .expect("undo completed merge");
        let post_undo_head = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
        assert_ne!(post_undo_head, merge_head);
    }

    #[test]
    fn undo_mid_merge_executes_merge_abort() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "base\n", "initial");
        repo.git(&["branch", "feature"]);
        repo.commit("a.txt", "main content\n", "main commit");
        repo.git(&["checkout", "feature"]);
        repo.commit("a.txt", "feature content\n", "feature commit");
        repo.git(&["checkout", "main"]);

        let journal = ActionJournal::new();
        journal.record(
            ActionType::Merge {
                previous_head: repo.git(&["rev-parse", "HEAD"]).trim().into(),
                target_ref: "feature".into(),
            },
            "Merge feature into main",
        );

        let _ = crate::core::exec::run_git_raw(repo.path(), &["merge", "feature"]);
        assert!(repo.file_path(".git/MERGE_HEAD").exists());

        journal.undo_latest(repo.path()).expect("undo mid-merge");
        assert!(!repo.file_path(".git/MERGE_HEAD").exists());
    }

    #[test]
    fn undo_checkout_switches_back_to_previous_ref() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "1\n", "initial");
        repo.git(&["branch", "feature"]);

        let journal = ActionJournal::new();
        journal.record(
            ActionType::Checkout {
                previous_ref: "main".into(),
            },
            "Checkout branch feature",
        );

        repo.git(&["checkout", "feature"]);
        assert_eq!(
            repo.git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            "feature"
        );

        journal.undo_latest(repo.path()).expect("undo checkout");
        assert_eq!(
            repo.git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            "main"
        );
    }

    #[test]
    fn redo_commit_and_checkout_flow() {
        let repo = FixtureRepo::new();
        let head1 = repo.commit("a.txt", "1\n", "initial");
        repo.git(&["branch", "feature"]);

        let journal = ActionJournal::new();
        journal.record(
            ActionType::Commit {
                previous_head: head1.clone(),
            },
            "Commit 2",
        );
        let head2 = repo.commit("b.txt", "2\n", "second commit");

        // Undo commit
        let undone = journal.undo_latest(repo.path()).expect("undo commit");
        assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), head1);
        assert_eq!(journal.get_redo_history().len(), 1);

        // Redo commit
        let redone = journal.redo_latest(repo.path()).expect("redo commit");
        assert_eq!(redone.id, undone.id);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), head2);
        assert_eq!(journal.get_redo_history().len(), 0);
        assert_eq!(journal.get_history().len(), 1);

        // Test record clears redo stack
        journal.undo_latest(repo.path()).expect("undo commit");
        assert_eq!(journal.get_redo_history().len(), 1);
        journal.record(
            ActionType::Checkout {
                previous_ref: "main".into(),
            },
            "Checkout feature",
        );
        assert_eq!(journal.get_redo_history().len(), 0);
    }

    #[test]
    fn redo_branch_delete_and_checkout() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "1\n", "initial");
        repo.git(&["branch", "feature"]);

        let journal = ActionJournal::new();
        journal.record(
            ActionType::Checkout {
                previous_ref: "main".into(),
            },
            "Checkout branch feature",
        );
        repo.git(&["checkout", "feature"]);

        journal.undo_latest(repo.path()).expect("undo checkout");
        assert_eq!(
            repo.git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            "main"
        );

        journal.redo_latest(repo.path()).expect("redo checkout");
        assert_eq!(
            repo.git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            "feature"
        );
    }

    #[test]
    fn undo_of_a_conflicted_stash_pop_does_not_duplicate_the_stash() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "base\n", "initial");
        repo.write("a.txt", "stashed\n");
        repo.git(&["stash", "push", "-m", "work"]);
        let stash_hash = repo.git(&["rev-parse", "stash@{0}"]).trim().to_string();
        repo.commit("a.txt", "committed\n", "conflicting commit");

        // The pop stops on a conflict, so git keeps the stash entry.
        let _ = crate::core::exec::run_git_raw(repo.path(), &["stash", "pop"]);

        let journal = ActionJournal::new();
        journal.record(
            ActionType::StashPop {
                stash_name: "stash@{0}".into(),
                stash_hash,
            },
            "Pop stash@{0}",
        );

        assert!(journal.undo_latest(repo.path()).is_err());
        let stashes = repo.git(&["stash", "list"]);
        assert_eq!(stashes.lines().count(), 1, "no duplicate stash: {stashes}");
        assert_eq!(journal.get_history().len(), 1, "snapshot kept for retry");
    }

    #[test]
    fn undo_completed_merge_keeps_uncommitted_work() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "1\n", "initial");
        repo.git(&["branch", "feature"]);
        repo.commit("b.txt", "2\n", "main commit");
        repo.git(&["checkout", "feature"]);
        repo.commit("c.txt", "3\n", "feature commit");
        repo.git(&["checkout", "main"]);
        let pre_merge = repo.head();

        let journal = ActionJournal::new();
        journal.record(
            ActionType::Merge {
                previous_head: pre_merge.clone(),
                target_ref: "feature".into(),
            },
            "Merge feature into main",
        );
        repo.git(&["merge", "feature", "--no-ff", "-m", "Merge commit"]);

        // Work started after the merge, in a file the merge did not touch.
        repo.write("a.txt", "edited after merge\n");

        journal.undo_latest(repo.path()).expect("undo merge");

        assert_eq!(repo.head(), pre_merge);
        assert_eq!(
            std::fs::read_to_string(repo.file_path("a.txt")).unwrap(),
            "edited after merge\n",
            "uncommitted work must survive undoing a merge"
        );
    }

    #[test]
    fn undo_of_a_clean_stash_pop_puts_the_work_back_on_the_stack() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "base\n", "initial");
        repo.write("a.txt", "stashed work\n");
        repo.git(&["stash", "push", "-m", "work"]);
        let stash_hash = repo.git(&["rev-parse", "stash@{0}"]).trim().to_string();
        repo.git(&["stash", "pop"]);

        let journal = ActionJournal::new();
        journal.record(
            ActionType::StashPop {
                stash_name: "stash@{0}".into(),
                stash_hash,
            },
            "Pop stash@{0}",
        );

        journal.undo_latest(repo.path()).expect("undo stash pop");

        assert_eq!(
            std::fs::read_to_string(repo.file_path("a.txt")).unwrap(),
            "base\n",
            "the working tree is clean again"
        );
        assert_eq!(repo.git(&["stash", "list"]).lines().count(), 1);
    }

    #[test]
    fn undo_of_a_cherry_pick_restores_the_previous_head() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "1\n", "initial");
        repo.git(&["branch", "feature"]);
        repo.git(&["checkout", "feature"]);
        let picked = repo.commit("b.txt", "2\n", "feature commit");
        repo.git(&["checkout", "main"]);
        let before = repo.head();

        let journal = ActionJournal::new();
        journal.record(
            ActionType::Commit {
                previous_head: before.clone(),
            },
            "Cherry-pick feature commit",
        );
        repo.git(&["cherry-pick", &picked]);
        assert_ne!(repo.head(), before);

        journal.undo_latest(repo.path()).expect("undo cherry-pick");

        assert_eq!(repo.head(), before);
    }

    #[test]
    fn undo_checkout_to_a_deleted_branch_fails_cleanly_and_keeps_the_entry() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "1\n", "initial");
        repo.git(&["checkout", "-b", "old"]);

        let journal = ActionJournal::new();
        journal.record(
            ActionType::Checkout {
                previous_ref: "old".into(),
            },
            "Checkout main",
        );
        repo.git(&["checkout", "main"]);
        repo.git(&["branch", "-D", "old"]);

        let err = journal.undo_latest(repo.path()).unwrap_err();
        assert!(err.to_string().contains("no longer exists"), "{err}");
        assert_eq!(journal.get_history().len(), 1);
        assert_eq!(
            repo.git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            "main"
        );
    }

    #[test]
    fn journal_ref_is_the_commit_hash_when_head_is_detached() {
        let repo = FixtureRepo::new();
        let head = repo.commit("a.txt", "1\n", "initial");
        assert_eq!(current_ref_for_journal(repo.path()), "main");
        repo.git(&["checkout", "--detach"]);
        assert_eq!(current_ref_for_journal(repo.path()), head);
    }
}
