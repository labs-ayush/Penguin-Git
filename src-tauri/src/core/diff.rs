use std::path::Path;

use serde::{Deserialize, Serialize};

use super::branch::reject_option_like;
use super::exec::{run_git, run_git_raw, GitError};
use super::log::{parse_log, Commit};

/// Unified diff text for a single path.
///
/// `staged` selects the index-vs-HEAD diff instead of worktree-vs-index — the
/// staging UI needs both views of the same file.
pub fn diff_file(repo_path: &Path, path: &str, staged: bool) -> Result<String, GitError> {
    let mut args = vec!["diff", "--no-color"];
    if staged {
        args.push("--cached");
    }
    // `--` terminates option parsing, so a file named like a flag (or a path
    // that collides with a ref name) can't be reinterpreted as one.
    args.push("--");
    args.push(path);
    run_git(repo_path, &args)
}

/// Unified diff for the entire working tree or index.
pub fn diff_repo(repo_path: &Path, staged: bool) -> Result<String, GitError> {
    let mut args = vec!["diff", "--no-color"];
    if staged {
        args.push("--cached");
    }
    run_git(repo_path, &args)
}

/// Unified diff for an entire commit.
///
/// `--first-parent` on merges keeps the output to what the merge actually
/// brought in, rather than the full combined diff against every parent.
pub fn diff_commit(repo_path: &Path, hash: &str) -> Result<String, GitError> {
    reject_option_like(hash)?;
    run_git(
        repo_path,
        &["show", "--no-color", "--first-parent", "--format=", hash],
    )
}

/// Unified diff for a single file within a commit — the same as [`diff_commit`]
/// scoped with a pathspec, for a commit-detail view where a file list lets you
/// drill into one file's change instead of the whole commit at once.
pub fn diff_commit_file(repo_path: &Path, hash: &str, path: &str) -> Result<String, GitError> {
    reject_option_like(hash)?;
    run_git(
        repo_path,
        &[
            "show",
            "--no-color",
            "--first-parent",
            "--format=",
            hash,
            "--",
            path,
        ],
    )
}

/// Diff of an untracked file against nothing, so new files preview like any other.
///
/// `--no-index` compares paths outside the index and exits 1 to mean "these
/// differ" — which is the expected outcome for every new file, not an error.
/// Hence `run_git_raw`: exit 1 with stdout is the success case here, and only a
/// code above 1 is a real failure.
pub fn diff_untracked(repo_path: &Path, path: &str) -> Result<String, GitError> {
    let output = run_git_raw(
        repo_path,
        &["diff", "--no-color", "--no-index", "--", "/dev/null", path],
    )?;

    match output.exit_code {
        Some(0) | Some(1) => Ok(output.stdout),
        exit_code => Err(GitError::CommandFailed {
            exit_code,
            stderr: output.stderr,
        }),
    }
}

/// Commits that touched `path`, following it across renames.
pub fn file_history(repo_path: &Path, path: &str, limit: usize) -> Result<Vec<Commit>, GitError> {
    let limit_arg = format!("--max-count={limit}");
    let raw = run_git(
        repo_path,
        &[
            "log",
            "--follow",
            &limit_arg,
            "--pretty=format:%H%x00%h%x00%an%x00%ae%x00%at%x00%P%x00%D%x00%s%x1e",
            "--",
            path,
        ],
    )?;
    Ok(parse_log(&raw))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlameLine {
    pub hash: String,
    pub author_name: String,
    /// Author timestamp, seconds since the Unix epoch.
    pub timestamp: i64,
    /// 1-indexed line number in the file as it exists now.
    pub line_number: usize,
    pub content: String,
    pub summary: String,
}

/// Per-line authorship for a file.
///
/// `--line-porcelain` repeats the full commit header for every line, so each
/// line is self-contained and we never have to carry state across git's
/// abbreviated repeat-blocks.
pub fn blame(repo_path: &Path, path: &str) -> Result<Vec<BlameLine>, GitError> {
    blame_at(repo_path, path, None)
}

/// Per-line authorship for a file as it was at `rev` (a commit, branch or
/// tag), or the working copy when `rev` is `None`. Lets a history view blame
/// the version the user is looking at rather than today's file.
pub fn blame_at(
    repo_path: &Path,
    path: &str,
    rev: Option<&str>,
) -> Result<Vec<BlameLine>, GitError> {
    let mut args = vec!["blame", "--line-porcelain"];
    if let Some(rev) = rev.filter(|r| !r.trim().is_empty()) {
        reject_option_like(rev)?;
        args.push(rev);
    }
    args.push("--");
    args.push(path);
    let raw = run_git(repo_path, &args)?;
    Ok(parse_blame(&raw))
}

/// Parses `git blame --line-porcelain` output.
///
/// Each line is a header block (`<hash> <orig-line> <final-line> [<count>]`,
/// then `key value` pairs) terminated by the content line, which is the only
/// line starting with a TAB.
pub fn parse_blame(raw: &str) -> Vec<BlameLine> {
    let mut lines = Vec::new();
    let mut hash = String::new();
    let mut author_name = String::new();
    let mut timestamp = 0i64;
    let mut summary = String::new();
    let mut line_number = 0usize;

    for line in raw.lines() {
        if let Some(content) = line.strip_prefix('\t') {
            lines.push(BlameLine {
                hash: std::mem::take(&mut hash),
                author_name: author_name.clone(),
                timestamp,
                line_number,
                content: content.to_string(),
                summary: summary.clone(),
            });
        } else if let Some(rest) = line.strip_prefix("author ") {
            author_name = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("author-time ") {
            timestamp = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("summary ") {
            summary = rest.to_string();
        } else if !line.starts_with(char::is_alphabetic) || is_header_line(line) {
            // Header: "<40-char hash> <orig line> <final line> [<lines in group>]"
            let mut parts = line.split(' ');
            if let (Some(h), Some(_orig), Some(final_line)) =
                (parts.next(), parts.next(), parts.next())
            {
                if h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit()) {
                    hash = h.to_string();
                    line_number = final_line.parse().unwrap_or(0);
                }
            }
        }
    }

    lines
}

/// A blame header starts with a full 40-character hex hash.
fn is_header_line(line: &str) -> bool {
    line.len() >= 40
        && line
            .split(' ')
            .next()
            .is_some_and(|first| first.len() == 40 && first.chars().all(|c| c.is_ascii_hexdigit()))
}

/// One file's change, as the MCP diff tools return it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    /// Path before the change; `None` for an added file.
    pub old_path: Option<String>,
    /// Path after the change; `None` for a deleted file.
    pub new_path: Option<String>,
    /// `added`, `deleted`, `renamed`, `copied` or `modified`.
    pub status: String,
    pub binary: bool,
    pub additions: usize,
    pub deletions: usize,
    pub hunks: Vec<DiffHunk>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffHunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    /// Text after the second `@@`, usually the enclosing function.
    pub section: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    /// `context`, `add` or `remove`.
    pub kind: String,
    pub content: String,
}

/// Parses `git diff` / `git show` unified output into one entry per file.
///
/// The MCP diff tools used to hand back the raw text, which clients then had
/// to re-parse themselves (and often got wrong for renames, binary files and
/// paths with spaces). Anything before the first `diff --git` line, such as a
/// commit header, is skipped.
pub fn parse_unified_diff(raw: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let (old, new) = split_diff_git_paths(rest);
            files.push(FileDiff {
                old_path: old,
                new_path: new,
                status: "modified".to_string(),
                binary: false,
                additions: 0,
                deletions: 0,
                hunks: Vec::new(),
            });
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };

        if let Some(hunk) = file.hunks.last_mut() {
            let (kind, content) = match line.as_bytes().first() {
                Some(b'+') => ("add", &line[1..]),
                Some(b'-') => ("remove", &line[1..]),
                Some(b' ') => ("context", &line[1..]),
                // An empty line inside a hunk is a context line whose
                // leading space was trimmed by an editor or transport.
                None => ("context", ""),
                Some(b'\\') => continue, // "\ No newline at end of file"
                _ => ("", ""),
            };
            if !kind.is_empty() {
                match kind {
                    "add" => file.additions += 1,
                    "remove" => file.deletions += 1,
                    _ => {}
                }
                hunk.lines.push(DiffLine {
                    kind: kind.to_string(),
                    content: content.to_string(),
                });
                continue;
            }
        }

        if let Some(header) = line.strip_prefix("@@ ") {
            if let Some(hunk) = parse_hunk_header(header) {
                file.hunks.push(hunk);
            }
        } else if line.starts_with("new file mode") {
            file.status = "added".to_string();
            file.old_path = None;
        } else if line.starts_with("deleted file mode") {
            file.status = "deleted".to_string();
            file.new_path = None;
        } else if let Some(path) = line.strip_prefix("rename from ") {
            file.status = "renamed".to_string();
            file.old_path = Some(unquote_git_path(path));
        } else if let Some(path) = line.strip_prefix("rename to ") {
            file.new_path = Some(unquote_git_path(path));
        } else if let Some(path) = line.strip_prefix("copy from ") {
            file.status = "copied".to_string();
            file.old_path = Some(unquote_git_path(path));
        } else if let Some(path) = line.strip_prefix("copy to ") {
            file.new_path = Some(unquote_git_path(path));
        } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
            file.binary = true;
        } else if let Some(path) = line.strip_prefix("--- ") {
            file.old_path = strip_side_prefix(path, "a/");
        } else if let Some(path) = line.strip_prefix("+++ ") {
            file.new_path = strip_side_prefix(path, "b/");
        }
    }

    files
}

/// Reads `-12,3 +12,4 @@ fn name` (the part after the leading `@@ `).
fn parse_hunk_header(header: &str) -> Option<DiffHunk> {
    let (ranges, section) = header.split_once("@@")?;
    let mut parts = ranges.split_whitespace();
    let (old_start, old_lines) = parse_range(parts.next()?.strip_prefix('-')?)?;
    let (new_start, new_lines) = parse_range(parts.next()?.strip_prefix('+')?)?;
    Some(DiffHunk {
        old_start,
        old_lines,
        new_start,
        new_lines,
        section: section.trim().to_string(),
        lines: Vec::new(),
    })
}

/// `12,3` -> (12, 3); a bare `12` means one line.
fn parse_range(range: &str) -> Option<(u32, u32)> {
    match range.split_once(',') {
        Some((start, len)) => Some((start.parse().ok()?, len.parse().ok()?)),
        None => Some((range.parse().ok()?, 1)),
    }
}

/// `a/src/x.rs` -> `src/x.rs`, `/dev/null` -> `None`, quoted paths decoded.
fn strip_side_prefix(path: &str, prefix: &str) -> Option<String> {
    let path = path.trim_end_matches('\t');
    if path == "/dev/null" {
        return None;
    }
    let path = unquote_git_path(path);
    Some(path.strip_prefix(prefix).unwrap_or(&path).to_string())
}

/// Splits the rest of a `diff --git a/x b/y` line into its two paths. Used
/// as a first guess; `---`/`+++` and rename lines, when present, override it.
fn split_diff_git_paths(rest: &str) -> (Option<String>, Option<String>) {
    if rest.starts_with('"') {
        // Quoted old path: read up to its closing quote.
        let mut escaped = false;
        for (i, c) in rest.char_indices().skip(1) {
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => {
                    let old = &rest[..=i];
                    let new = rest[i + 1..].trim_start();
                    return (strip_side_prefix(old, "a/"), strip_side_prefix(new, "b/"));
                }
                _ => escaped = false,
            }
        }
        return (None, None);
    }
    // Unquoted: both sides are usually the same path, so split in the middle
    // at " b/" when the halves match, falling back to the last " b/".
    let mut candidates = rest
        .match_indices(" b/")
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    candidates.sort_by_key(|i| (rest.len() as isize / 2 - *i as isize).abs());
    match candidates.first() {
        Some(&i) => (
            strip_side_prefix(&rest[..i], "a/"),
            strip_side_prefix(&rest[i + 1..], "b/"),
        ),
        None => (None, None),
    }
}

/// Decodes git's C-style quoting (`"dir/caf\303\251 file.txt"`) used for
/// paths with spaces at the ends, quotes, backslashes or non-ASCII bytes.
fn unquote_git_path(path: &str) -> String {
    let Some(inner) = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')) else {
        return path.to_string();
    };
    let mut bytes = Vec::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u8; 4];
            bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        match chars.next() {
            Some('n') => bytes.push(b'\n'),
            Some('t') => bytes.push(b'\t'),
            Some('r') => bytes.push(b'\r'),
            Some('a') => bytes.push(0x07),
            Some('b') => bytes.push(0x08),
            Some('f') => bytes.push(0x0c),
            Some('v') => bytes.push(0x0b),
            Some(d @ '0'..='7') => {
                let mut value = d.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    match chars.peek().and_then(|c| c.to_digit(8)) {
                        Some(digit) => {
                            value = value * 8 + digit;
                            chars.next();
                        }
                        None => break,
                    }
                }
                bytes.push(value as u8);
            }
            Some(other) => {
                let mut buf = [0u8; 4];
                bytes.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
            }
            None => bytes.push(b'\\'),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_support::FixtureRepo;

    #[test]
    fn parse_unified_diff_reads_modified_added_deleted_renamed_and_binary_files() {
        let raw = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@ fn main()
 keep
-old
+new
 keep
\\ No newline at end of file
diff --git a/added.txt b/added.txt
new file mode 100644
index 0000000..3333333
--- /dev/null
+++ b/added.txt
@@ -0,0 +1 @@
+hello
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
index 4444444..0000000
--- a/gone.txt
+++ /dev/null
@@ -1 +0,0 @@
-bye
diff --git a/old name.txt b/new name.txt
similarity index 100%
rename from old name.txt
rename to new name.txt
diff --git a/logo.png b/logo.png
index 5555555..6666666 100644
Binary files a/logo.png and b/logo.png differ
diff --git \"a/caf\\303\\251.txt\" \"b/caf\\303\\251.txt\"
index 7777777..8888888 100644
--- \"a/caf\\303\\251.txt\"
+++ \"b/caf\\303\\251.txt\"
@@ -1 +1 @@
-a
+b
";
        let files = parse_unified_diff(raw);
        assert_eq!(files.len(), 6);

        let modified = &files[0];
        assert_eq!(modified.status, "modified");
        assert_eq!(modified.new_path.as_deref(), Some("src/lib.rs"));
        assert_eq!((modified.additions, modified.deletions), (1, 1));
        let hunk = &modified.hunks[0];
        assert_eq!(
            (
                hunk.old_start,
                hunk.old_lines,
                hunk.new_start,
                hunk.new_lines
            ),
            (1, 3, 1, 3)
        );
        assert_eq!(hunk.section, "fn main()");
        let kinds: Vec<&str> = hunk.lines.iter().map(|l| l.kind.as_str()).collect();
        assert_eq!(kinds, ["context", "remove", "add", "context"]);
        assert_eq!(hunk.lines[2].content, "new");

        assert_eq!(files[1].status, "added");
        assert_eq!(files[1].old_path, None);
        assert_eq!(
            files[1].hunks[0].new_lines, 1,
            "a bare start means one line"
        );

        assert_eq!(files[2].status, "deleted");
        assert_eq!(files[2].new_path, None);

        assert_eq!(files[3].status, "renamed");
        assert_eq!(files[3].old_path.as_deref(), Some("old name.txt"));
        assert_eq!(files[3].new_path.as_deref(), Some("new name.txt"));

        assert!(files[4].binary);
        assert_eq!(files[5].new_path.as_deref(), Some("café.txt"));
    }

    #[test]
    fn diff_repo_output_parses_into_files() {
        let repo = FixtureRepo::new();
        repo.commit("dir with space/a.txt", "one\ntwo\n", "Initial commit");
        repo.write("dir with space/a.txt", "one\nTWO\n");

        let files = parse_unified_diff(&diff_repo(repo.path(), false).expect("diff"));
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].old_path.as_deref(), Some("dir with space/a.txt"));
        assert_eq!(files[0].new_path.as_deref(), Some("dir with space/a.txt"));
        assert_eq!((files[0].additions, files[0].deletions), (1, 1));
    }

    #[test]
    fn diff_file_shows_unstaged_edits() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "original\n", "Initial commit");
        repo.write("a.txt", "changed\n");

        let diff = diff_file(repo.path(), "a.txt", false).expect("diff should succeed");

        assert!(diff.contains("-original"));
        assert!(diff.contains("+changed"));
    }

    #[test]
    fn diff_file_staged_and_unstaged_are_different_views() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "one\n", "Initial commit");
        repo.write("a.txt", "two\n");
        repo.git(&["add", "a.txt"]);
        repo.write("a.txt", "three\n");

        let staged = diff_file(repo.path(), "a.txt", true).expect("staged diff");
        let unstaged = diff_file(repo.path(), "a.txt", false).expect("unstaged diff");

        // Staged holds one->two; unstaged holds two->three.
        assert!(
            staged.contains("+two"),
            "staged diff should show the indexed change"
        );
        assert!(
            unstaged.contains("+three"),
            "unstaged diff should show the worktree change"
        );
        assert!(!unstaged.contains("+two"));
    }

    #[test]
    fn diff_commit_shows_that_commits_changes() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "first\n", "First");
        let second = repo.commit("b.txt", "second\n", "Second");

        let diff = diff_commit(repo.path(), &second).expect("show should succeed");

        assert!(diff.contains("b.txt"));
        assert!(diff.contains("+second"));
        assert!(
            !diff.contains("+first"),
            "only this commit's changes belong here"
        );
    }

    #[test]
    fn diff_commit_file_scopes_to_a_single_path() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "first\n", "First");
        repo.write("a.txt", "first\nmore a\n");
        repo.git(&["add", "a.txt"]);
        repo.write("b.txt", "second\n");
        repo.git(&["add", "b.txt"]);
        let second = repo.commit_all("Touch both files");

        let diff = diff_commit_file(repo.path(), &second, "b.txt").expect("show should succeed");

        assert!(diff.contains("b.txt"));
        assert!(diff.contains("+second"));
        assert!(
            !diff.contains("a.txt"),
            "scoping to b.txt must exclude a.txt's hunk"
        );
    }

    #[test]
    fn file_history_follows_a_rename() {
        let repo = FixtureRepo::new();
        repo.commit("before.txt", "stable content here\n", "Add before.txt");
        repo.git(&["mv", "before.txt", "after.txt"]);
        repo.commit_all("Rename to after.txt");

        let history = file_history(repo.path(), "after.txt", 50).expect("history should succeed");

        assert_eq!(history.len(), 2, "--follow should reach past the rename");
        assert_eq!(history[1].subject, "Add before.txt");
    }

    #[test]
    fn blame_attributes_each_line_to_its_commit() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "line one\n", "First");
        repo.write("a.txt", "line one\nline two\n");
        repo.git(&["add", "a.txt"]);
        let second = repo.commit_all("Second");

        let lines = blame(repo.path(), "a.txt").expect("blame should succeed");

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].content, "line one");
        assert_eq!(lines[1].content, "line two");
        assert_eq!(
            lines[1].hash, second,
            "the new line belongs to the newer commit"
        );
        assert_ne!(lines[0].hash, lines[1].hash);
        assert_eq!(lines[0].line_number, 1);
        assert_eq!(lines[1].line_number, 2);
        assert_eq!(lines[1].author_name, "PenguinGit Test");
        assert_eq!(lines[1].summary, "Second");
    }

    #[test]
    fn diff_untracked_treats_exit_code_one_as_content() {
        let repo = FixtureRepo::new();
        repo.commit("seed.txt", "x", "Initial commit");
        repo.write("new.txt", "brand new line\n");

        // `diff --no-index` exits 1 here; if that were treated as a failure the
        // staging UI could never preview a newly added file.
        let diff = diff_untracked(repo.path(), "new.txt").expect("untracked diff should succeed");

        assert!(diff.contains("+brand new line"));
    }

    // -- Blame parsing -------------------------------------------------------

    /// One `--line-porcelain` block: header, headers, then the TAB-prefixed content.
    fn blame_block(hash: &str, line: usize, content: &str) -> String {
        format!(
            "{hash} {line} {line} 1\n\
             author Ada Lovelace\n\
             author-mail <ada@example.invalid>\n\
             author-time 1700000000\n\
             author-tz +0000\n\
             summary the summary line\n\
             filename a.txt\n\
             \t{content}\n"
        )
    }

    const HASH_A: &str = "1111111111111111111111111111111111111111";

    #[test]
    fn parse_blame_handles_an_empty_file() {
        assert!(parse_blame("").is_empty());
    }

    #[test]
    fn parse_blame_keeps_leading_whitespace_in_the_content() {
        // Only the first TAB is git's delimiter. Trimming further would silently
        // reindent every blamed line of an indented file.
        let raw = blame_block(HASH_A, 1, "    indented with spaces")
            + &blame_block(HASH_A, 2, "\tindented with a tab");

        let lines = parse_blame(&raw);

        assert_eq!(lines[0].content, "    indented with spaces");
        assert_eq!(lines[1].content, "\tindented with a tab");
    }

    #[test]
    fn parse_blame_keeps_an_empty_line() {
        let raw = blame_block(HASH_A, 1, "");

        let lines = parse_blame(&raw);

        assert_eq!(lines.len(), 1, "a blank line still belongs to a commit");
        assert_eq!(lines[0].content, "");
        assert_eq!(lines[0].line_number, 1);
    }

    #[test]
    fn parse_blame_reads_the_header_fields() {
        let lines = parse_blame(&blame_block(HASH_A, 7, "let x = 1;"));

        assert_eq!(lines[0].hash, HASH_A);
        assert_eq!(lines[0].author_name, "Ada Lovelace");
        assert_eq!(lines[0].timestamp, 1_700_000_000);
        assert_eq!(lines[0].summary, "the summary line");
        assert_eq!(lines[0].line_number, 7);
    }

    #[test]
    fn parse_blame_does_not_mistake_content_for_a_header() {
        // A source line that happens to start with 40 hex characters looks
        // exactly like a blame header — the TAB prefix is what tells them apart.
        let raw = blame_block(HASH_A, 1, "2222222222222222222222222222222222222222 1 1 1");

        let lines = parse_blame(&raw);

        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].hash, HASH_A, "the real header must still win");
    }

    #[test]
    fn blame_on_an_uncommitted_edit_attributes_it_to_the_working_tree() {
        // git blames not-yet-committed lines against the all-zero hash. Dropping
        // them would leave holes in the gutter next to the user's own edits.
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "committed\n", "First");
        repo.write("a.txt", "committed\nuncommitted\n");

        let lines = blame(repo.path(), "a.txt").expect("blame");

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].content, "uncommitted");
        assert!(
            lines[1].hash.chars().all(|c| c == '0'),
            "an uncommitted line blames to the zero hash, got {}",
            lines[1].hash
        );
    }

    // -- Option-injection safety --------------------------------------------

    #[test]
    fn a_path_that_looks_like_a_flag_is_diffed_as_a_path() {
        // `--` before the pathspec is what stops git reading `-x.txt` as an option.
        let repo = FixtureRepo::new();
        repo.commit("-x.txt", "original\n", "Add a file named like a flag");
        repo.write("-x.txt", "changed\n");

        let diff = diff_file(repo.path(), "-x.txt", false).expect("diff");

        assert!(diff.contains("+changed"), "got: {diff}");
    }

    #[test]
    fn file_history_works_for_a_path_that_looks_like_a_flag() {
        let repo = FixtureRepo::new();
        repo.commit("--cached", "content\n", "Add a confusing filename");

        let history = file_history(repo.path(), "--cached", 10).expect("history");

        assert_eq!(history.len(), 1);
        assert_eq!(history[0].subject, "Add a confusing filename");
    }

    #[test]
    fn diff_commit_rejects_option_like_hash() {
        let repo = FixtureRepo::new();
        let res = diff_commit(repo.path(), "--help");
        assert!(res.is_err());
    }

    #[test]
    fn diff_commit_file_rejects_option_like_hash() {
        let repo = FixtureRepo::new();
        let res = diff_commit_file(repo.path(), "--help", "a.txt");
        assert!(res.is_err());
    }

    // -- Diff selection ------------------------------------------------------

    #[test]
    fn diff_commit_on_a_merge_shows_only_what_the_merge_brought_in() {
        // Without `--first-parent`, `git show` on a merge prints a combined diff
        // that is near-unreadable and often empty for a clean merge.
        let repo = FixtureRepo::new();
        repo.commit("base.txt", "base\n", "Base");

        repo.git(&["checkout", "-b", "feature"]);
        repo.commit("feature.txt", "from the feature branch\n", "Feature work");

        repo.git(&["checkout", "main"]);
        repo.commit("main.txt", "mainline\n", "Mainline work");
        repo.git(&["merge", "--no-ff", "feature", "-m", "Merge feature"]);

        let diff = diff_commit(repo.path(), &repo.head()).expect("show");

        assert!(
            diff.contains("feature.txt"),
            "the merge brought feature.txt in, got: {diff}"
        );
        assert!(
            !diff.contains("main.txt"),
            "mainline work already existed on the first parent"
        );
    }

    #[test]
    fn file_history_stops_at_the_limit() {
        let repo = FixtureRepo::new();
        for i in 0..5 {
            repo.commit("a.txt", &format!("revision {i}\n"), &format!("Change {i}"));
        }

        let history = file_history(repo.path(), "a.txt", 2).expect("history");

        assert_eq!(history.len(), 2);
        assert_eq!(history[0].subject, "Change 4", "newest first");
    }

    #[test]
    fn diff_file_is_empty_when_nothing_changed() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "unchanged\n", "Initial commit");

        let diff = diff_file(repo.path(), "a.txt", false).expect("diff");

        assert!(diff.trim().is_empty(), "got: {diff}");
    }

    #[test]
    fn blame_at_a_commit_reads_that_version_of_the_file() {
        let repo = FixtureRepo::new();
        let first = repo.commit("a.txt", "old line\n", "first");
        repo.commit("a.txt", "new line\n", "second");

        let now = blame_at(repo.path(), "a.txt", None).expect("blame now");
        let then = blame_at(repo.path(), "a.txt", Some(&first)).expect("blame then");

        assert_eq!(now[0].content, "new line");
        assert_eq!(then[0].content, "old line");
        assert_eq!(then[0].hash, first);
    }

    #[test]
    fn blame_at_rejects_option_like_revisions() {
        let repo = FixtureRepo::new();
        repo.commit("a.txt", "x\n", "first");
        assert!(blame_at(repo.path(), "a.txt", Some("--reverse")).is_err());
    }
}
