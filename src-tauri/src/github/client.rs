use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, USER_AGENT};
use serde::{Deserialize, Serialize};

use super::{GitHostClient, LaunchpadItem};

#[derive(Debug, Clone)]
pub struct GithubClient {
    pub token: String,
    pub http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
struct GithubUser {
    login: String,
}

#[derive(Debug, Deserialize)]
struct GithubUserMinimal {
    login: String,
}

#[derive(Debug, Deserialize)]
struct GithubPullRequest {
    number: u64,
    title: String,
    html_url: String,
    state: String,
    updated_at: String,
    user: GithubUserMinimal,
    #[serde(default)]
    draft: bool,
}

#[derive(Debug, Deserialize)]
struct SearchNumber {
    number: u64,
}

#[derive(Debug, Deserialize)]
struct SearchResults {
    items: Vec<SearchNumber>,
}

#[derive(Debug, Deserialize)]
struct GithubIssue {
    number: u64,
    title: String,
    html_url: String,
    state: String,
    updated_at: String,
    user: GithubUserMinimal,
    pull_request: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
struct CreatePrBody<'a> {
    title: &'a str,
    body: &'a str,
    head: &'a str,
    base: &'a str,
}

/// Turns a failed GitHub response into a message that says what went wrong,
/// using the `message` GitHub puts in its JSON error body (rate limits, bad
/// tokens, missing repos) when there is one.
fn describe_api_error(what: &str, status: reqwest::StatusCode, body: &str) -> String {
    let detail = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.get("message")
                .and_then(|m| m.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| body.trim().to_string());
    if detail.is_empty() {
        format!("Couldn't load {what} from GitHub ({status})")
    } else {
        format!("Couldn't load {what} from GitHub ({status}): {detail}")
    }
}

async fn api_error(what: &str, res: reqwest::Response) -> String {
    let status = res.status();
    let body = res.text().await.unwrap_or_default();
    describe_api_error(what, status, &body)
}

impl GithubClient {
    pub fn new(token: String) -> Result<Self, String> {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static("PenguinGit"));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/vnd.github.v3+json"),
        );
        let auth_val = format!("Bearer {}", token.trim());
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&auth_val).map_err(|e| format!("Invalid token header: {e}"))?,
        );

        let http = reqwest::Client::builder()
            .default_headers(headers)
            .build()
            .map_err(|e| format!("Failed to build reqwest client: {e}"))?;

        Ok(Self { token, http })
    }

    pub async fn test_connection(&self) -> Result<String, String> {
        let res = self
            .http
            .get("https://api.github.com/user")
            .send()
            .await
            .map_err(|e| format!("HTTP request error: {e}"))?;

        if !res.status().is_success() {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            return Err(format!("GitHub API error ({status}): {text}"));
        }

        let user: GithubUser = res
            .json()
            .await
            .map_err(|e| format!("Failed to parse user response: {e}"))?;

        Ok(user.login)
    }

    pub async fn get_current_user_login(&self) -> Option<String> {
        self.test_connection().await.ok()
    }

    /// Numbers of the repo's open pull requests whose reviews add up to an
    /// approval. The pulls list doesn't carry review state, and asking for
    /// each PR's reviews costs a request per PR, so one search does it.
    async fn approved_pr_numbers(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<std::collections::HashSet<u64>, String> {
        let query = format!("repo:{owner}/{repo} is:pr is:open review:approved");
        let res = self
            .http
            .get("https://api.github.com/search/issues")
            .query(&[("q", query.as_str()), ("per_page", "100")])
            .send()
            .await
            .map_err(|e| format!("HTTP error: {e}"))?;

        if !res.status().is_success() {
            return Err(api_error("pull request reviews", res).await);
        }

        let results: SearchResults = res
            .json()
            .await
            .map_err(|e| format!("Failed to parse review search: {e}"))?;
        Ok(results.items.into_iter().map(|i| i.number).collect())
    }
}

impl GitHostClient for GithubClient {
    async fn search_prs(&self, owner: &str, repo: &str) -> Result<Vec<LaunchpadItem>, String> {
        let current_user = self.get_current_user_login().await.unwrap_or_default();
        let url =
            format!("https://api.github.com/repos/{owner}/{repo}/pulls?state=open&per_page=100");

        let res = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("HTTP error: {e}"))?;

        if !res.status().is_success() {
            return Err(api_error("pull requests", res).await);
        }

        let prs: Vec<GithubPullRequest> = res
            .json()
            .await
            .map_err(|e| format!("Failed to parse PRs: {e}"))?;

        let approved = self.approved_pr_numbers(owner, repo).await?;

        let repo_slug = format!("{owner}/{repo}");
        let mut items = Vec::new();

        for pr in prs {
            let category = categorize_pr(
                &pr.user.login,
                &current_user,
                pr.draft,
                approved.contains(&pr.number),
            )
            .to_string();

            items.push(LaunchpadItem {
                kind: "pr".to_string(),
                title: pr.title,
                number: pr.number,
                repo: repo_slug.clone(),
                url: pr.html_url,
                category,
                updated_at: pr.updated_at,
                author: pr.user.login,
                state: pr.state,
            });
        }

        Ok(items)
    }

    async fn get_pr(&self, owner: &str, repo: &str, number: u64) -> Result<LaunchpadItem, String> {
        let url = format!("https://api.github.com/repos/{owner}/{repo}/pulls/{number}");
        let res = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("HTTP error: {e}"))?;

        if !res.status().is_success() {
            return Err(format!("GitHub API returned {}", res.status()));
        }

        let pr: GithubPullRequest = res
            .json()
            .await
            .map_err(|e| format!("Failed to parse PR: {e}"))?;

        let current_user = self.get_current_user_login().await.unwrap_or_default();
        let approved = self.approved_pr_numbers(owner, repo).await?;

        let category = categorize_pr(
            &pr.user.login,
            &current_user,
            pr.draft,
            approved.contains(&pr.number),
        )
        .to_string();

        Ok(LaunchpadItem {
            kind: "pr".to_string(),
            title: pr.title,
            number: pr.number,
            repo: format!("{owner}/{repo}"),
            url: pr.html_url,
            category,
            updated_at: pr.updated_at,
            author: pr.user.login,
            state: pr.state,
        })
    }

    async fn create_pr(
        &self,
        owner: &str,
        repo: &str,
        title: &str,
        body: &str,
        head: &str,
        base: &str,
    ) -> Result<LaunchpadItem, String> {
        let url = format!("https://api.github.com/repos/{owner}/{repo}/pulls");
        let payload = CreatePrBody {
            title,
            body,
            head,
            base,
        };

        let res = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("HTTP error: {e}"))?;

        if !res.status().is_success() {
            let status = res.status();
            let err_text = res.text().await.unwrap_or_default();
            return Err(format!("Failed to create PR ({status}): {err_text}"));
        }

        let pr: GithubPullRequest = res
            .json()
            .await
            .map_err(|e| format!("Failed to parse created PR: {e}"))?;

        Ok(LaunchpadItem {
            kind: "pr".to_string(),
            title: pr.title,
            number: pr.number,
            repo: format!("{owner}/{repo}"),
            url: pr.html_url,
            category: "Your PRs".to_string(),
            updated_at: pr.updated_at,
            author: pr.user.login,
            state: pr.state,
        })
    }

    async fn get_issues(&self, owner: &str, repo: &str) -> Result<Vec<LaunchpadItem>, String> {
        let url =
            format!("https://api.github.com/repos/{owner}/{repo}/issues?state=open&per_page=100");

        let res = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("HTTP error: {e}"))?;

        // 410 Gone means the repository has issues turned off: no issues to
        // show, not a failure.
        if res.status() == reqwest::StatusCode::GONE {
            return Ok(Vec::new());
        }
        if !res.status().is_success() {
            return Err(api_error("issues", res).await);
        }

        let raw_issues: Vec<GithubIssue> = res
            .json()
            .await
            .map_err(|e| format!("Failed to parse issues: {e}"))?;

        let repo_slug = format!("{owner}/{repo}");
        let mut items = Vec::new();

        for issue in raw_issues {
            if issue.pull_request.is_some() {
                continue;
            }

            items.push(LaunchpadItem {
                kind: "issue".to_string(),
                title: issue.title,
                number: issue.number,
                repo: repo_slug.clone(),
                url: issue.html_url,
                category: "Issues".to_string(),
                updated_at: issue.updated_at,
                author: issue.user.login,
                state: issue.state,
            });
        }

        Ok(items)
    }

    async fn get_launchpad_items(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<Vec<LaunchpadItem>, String> {
        // Errors are passed on, so Launchpad can say what went wrong (an
        // expired token, a rate limit) instead of showing an empty list.
        let mut all_items = self.search_prs(owner, repo).await?;
        all_items.append(&mut self.get_issues(owner, repo).await?);
        Ok(all_items)
    }
}

/// Which Launchpad group a pull request goes in. An approved PR that isn't a
/// draft is ready to merge whoever wrote it; otherwise it's yours or it's
/// waiting on a review.
pub(crate) fn categorize_pr(
    author: &str,
    current_user: &str,
    draft: bool,
    approved: bool,
) -> &'static str {
    if approved && !draft {
        "Ready to merge"
    } else if author == current_user {
        "Your PRs"
    } else {
        "Needs review"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_client_initialization_sets_auth_header() {
        let client = GithubClient::new("ghp_test123".to_string());
        assert!(client.is_ok());
        let client = client.unwrap();
        assert_eq!(client.token, "ghp_test123");
    }

    #[test]
    fn api_errors_say_what_github_said() {
        let msg = describe_api_error(
            "pull requests",
            reqwest::StatusCode::FORBIDDEN,
            r#"{"message":"API rate limit exceeded for user ID 1."}"#,
        );
        assert!(msg.contains("pull requests"), "{msg}");
        assert!(msg.contains("403"), "{msg}");
        assert!(msg.contains("API rate limit exceeded"), "{msg}");

        let bare = describe_api_error("issues", reqwest::StatusCode::BAD_GATEWAY, "");
        assert!(bare.contains("issues") && bare.contains("502"), "{bare}");
    }

    #[test]
    fn test_pr_categorization() {
        let me = "alice";

        // Not yet approved: grouped by who wrote it.
        assert_eq!(categorize_pr("alice", me, false, false), "Your PRs");
        assert_eq!(categorize_pr("bob", me, false, false), "Needs review");

        // Approved and not a draft: ready to merge, whoever wrote it.
        assert_eq!(categorize_pr("alice", me, false, true), "Ready to merge");
        assert_eq!(categorize_pr("bob", me, false, true), "Ready to merge");

        // A draft isn't ready to merge even with an approval.
        assert_eq!(categorize_pr("alice", me, true, true), "Your PRs");
        assert_eq!(categorize_pr("bob", me, true, true), "Needs review");
    }

    #[test]
    fn pull_requests_without_a_draft_field_are_not_drafts() {
        let pr: GithubPullRequest = serde_json::from_str(
            r#"{"number":1,"title":"t","html_url":"u","state":"open","updated_at":"x","user":{"login":"a"}}"#,
        )
        .unwrap();
        assert!(!pr.draft);
    }
}
