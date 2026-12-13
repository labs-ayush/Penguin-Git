use std::path::{Path, PathBuf};

use crate::core::remote::{get_repo_origin as core_get_repo_origin, RepoOrigin};
use crate::github::client::GithubClient;
use crate::github::{
    delete_github_token as core_delete_github_token, get_github_token as core_get_github_token,
    has_github_token, save_github_token as core_save_github_token, GitHostClient, LaunchpadItem,
};

pub fn slugify_issue_title(number: u64, title: &str) -> String {
    let slug: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();

    let mut parts: Vec<&str> = slug.split('-').filter(|s| !s.is_empty()).collect();
    // Limit to max 6 words for clean branch names
    if parts.len() > 6 {
        parts.truncate(6);
    }
    let slugified = parts.join("-");
    if slugified.is_empty() {
        format!("{number}-issue")
    } else {
        format!("{number}-{slugified}")
    }
}

// The `keyring` crate's Linux backend makes blocking D-Bus calls to the
// Secret Service. Run every keyring access in `spawn_blocking` — calling it
// directly on a plain (non-async) `#[tauri::command]` deadlocks the GTK main
// loop if the D-Bus call needs that same loop to make progress.

#[tauri::command]
pub async fn save_github_token(token: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || core_save_github_token(&token))
        .await
        .map_err(|e| format!("Keyring task failed: {e}"))?
}

#[tauri::command]
pub async fn get_github_token() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(has_github_token)
        .await
        .map_err(|e| format!("Keyring task failed: {e}"))
}

#[tauri::command]
pub async fn delete_github_token() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(core_delete_github_token)
        .await
        .map_err(|e| format!("Keyring task failed: {e}"))?
}

#[tauri::command]
pub async fn test_github_token(token: Option<String>) -> Result<String, String> {
    let pat = match token {
        Some(t) if !t.trim().is_empty() => t.trim().to_string(),
        _ => get_token().await?,
    };

    let client = GithubClient::new(pat)?;
    client.test_connection().await
}

#[tauri::command]
pub fn get_repo_origin(repo_path: String) -> Result<RepoOrigin, String> {
    let path = PathBuf::from(repo_path);
    core_get_repo_origin(&path).map_err(|e| e.to_string())
}

async fn get_token() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(core_get_github_token)
        .await
        .map_err(|e| format!("Keyring task failed: {e}"))?
}

#[tauri::command]
pub async fn github_search_prs(repo_path: String) -> Result<Vec<LaunchpadItem>, String> {
    let origin = get_repo_origin(repo_path)?;
    let pat = get_token().await?;
    let client = GithubClient::new(pat)?;
    client.search_prs(&origin.owner, &origin.repo).await
}

#[tauri::command]
pub async fn github_get_launchpad_items(repo_path: String) -> Result<Vec<LaunchpadItem>, String> {
    let origin = get_repo_origin(repo_path)?;
    let pat = get_token().await?;
    let client = GithubClient::new(pat)?;
    client
        .get_launchpad_items(&origin.owner, &origin.repo)
        .await
}

#[tauri::command]
pub async fn github_get_pr(repo_path: String, number: u64) -> Result<LaunchpadItem, String> {
    let origin = get_repo_origin(repo_path)?;
    let pat = get_token().await?;
    let client = GithubClient::new(pat)?;
    client.get_pr(&origin.owner, &origin.repo, number).await
}

#[tauri::command]
pub async fn github_create_pr(
    repo_path: String,
    title: String,
    body: String,
    head: String,
    base: String,
) -> Result<LaunchpadItem, String> {
    let origin = get_repo_origin(repo_path)?;
    let pat = get_token().await?;
    let client = GithubClient::new(pat)?;
    client
        .create_pr(&origin.owner, &origin.repo, &title, &body, &head, &base)
        .await
}

/// Switches to an issue's branch, creating it from HEAD only when it doesn't
/// exist yet. Starting an issue a second time goes back to the existing branch
/// and its commits rather than failing on (or replacing) the name. Returns
/// true when the branch already existed.
fn switch_to_issue_branch(
    repo_path: &Path,
    branch_name: &str,
) -> Result<bool, crate::core::GitError> {
    let full_ref = format!("refs/heads/{branch_name}");
    let exists = crate::core::exec::run_git_raw(
        repo_path,
        &["rev-parse", "--verify", "--quiet", &full_ref],
    )?
    .success();

    if exists {
        crate::core::branch::checkout(repo_path, branch_name)?;
    } else {
        crate::core::branch::checkout_new(repo_path, branch_name, None)?;
    }
    Ok(exists)
}

#[tauri::command]
pub fn start_work_on_issue(
    state: tauri::State<'_, crate::core::repo::AppState>,
    repo_path: String,
    number: u64,
    title: String,
) -> Result<String, String> {
    let path = PathBuf::from(&repo_path);
    let branch_name = slugify_issue_title(number, &title);

    // Recorded like any other checkout, so Undo can take the user back to the
    // branch they were on before starting the issue.
    let previous_ref = crate::core::undo::current_ref_for_journal(&path);

    let resumed = switch_to_issue_branch(&path, &branch_name).map_err(|e| e.to_string())?;

    let verb = if resumed { "Resume" } else { "Start" };
    state.get_journal(&repo_path).record(
        crate::core::undo::ActionType::Checkout { previous_ref },
        format!("{verb} work on issue #{number}"),
    );
    state.refresh_head_branches();

    Ok(branch_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugifies_issue_titles_correctly() {
        assert_eq!(
            slugify_issue_title(123, "Fix login bug & session timeout!"),
            "123-fix-login-bug-session-timeout"
        );
        assert_eq!(
            slugify_issue_title(42, "Add dark mode toggle to UI layout components"),
            "42-add-dark-mode-toggle-to-ui"
        );
        assert_eq!(slugify_issue_title(99, "!!!"), "99-issue");
    }

    #[test]
    fn starting_an_issue_again_returns_to_its_existing_branch() {
        let repo = crate::core::test_support::FixtureRepo::new();
        repo.commit("a.txt", "v1\n", "Initial commit");

        let first = switch_to_issue_branch(repo.path(), "7-fix-login").unwrap();
        assert!(!first, "the branch is new the first time");
        let work = repo.commit("a.txt", "v2\n", "Work on the issue");
        repo.git(&["checkout", "-"]);

        let second = switch_to_issue_branch(repo.path(), "7-fix-login")
            .expect("starting the same issue again should not fail");
        assert!(second, "the existing branch is reused");
        assert_eq!(
            repo.git(&["branch", "--show-current"]).trim(),
            "7-fix-login"
        );
        assert_eq!(repo.head(), work, "the branch keeps its commits");
    }
}
