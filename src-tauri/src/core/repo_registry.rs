use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredRepo {
    pub id: String,
    pub path: String,
    pub display_name: String,
    pub last_opened_at: String,
    pub kind: String,
    pub primary_repo_id: Option<String>,
}

/// SQLite-backed repository registry.
///
/// Stores recently opened repositories, their kinds (plain / worktree / submodule),
/// and relationships. Designed to be extensible for future Cloud Workspaces data.
pub struct RepoRegistry {
    pub(crate) conn: Mutex<rusqlite::Connection>,
}

impl RepoRegistry {
    pub fn open(db_path: &Path) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = rusqlite::Connection::open(db_path)?;
        // WAL lets readers and a writer work at the same time, and the busy
        // timeout makes a second connection (the MCP server, another window)
        // wait briefly for a lock instead of failing at once with
        // "database is locked".
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        let registry = Self {
            conn: Mutex::new(conn),
        };
        registry.init_schema()?;
        Ok(registry)
    }

    pub fn open_in_memory() -> Result<Self, rusqlite::Error> {
        let conn = rusqlite::Connection::open_in_memory()?;
        let registry = Self {
            conn: Mutex::new(conn),
        };
        registry.init_schema()?;
        Ok(registry)
    }

    fn init_schema(&self) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().expect("registry db mutex poisoned");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS repos (
                id TEXT PRIMARY KEY,
                path TEXT NOT NULL UNIQUE,
                display_name TEXT NOT NULL,
                last_opened_at TEXT NOT NULL,
                kind TEXT NOT NULL,
                primary_repo_id TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_repos_last_opened ON repos(last_opened_at DESC);
            CREATE TABLE IF NOT EXISTS workspaces (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS workspace_repos (
                workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
                repo_id TEXT NOT NULL,
                added_at TEXT NOT NULL,
                PRIMARY KEY (workspace_id, repo_id)
            );
            -- The primary key serves lookups by workspace; this serves the
            -- join from a repo to its workspaces.
            CREATE INDEX IF NOT EXISTS idx_workspace_repos_repo ON workspace_repos(repo_id);",
        )?;
        Ok(())
    }

    pub fn upsert_repo(&self, repo: &RegisteredRepo) -> Result<(), rusqlite::Error> {
        let mut conn = self.conn.lock().expect("registry db mutex poisoned");
        let tx = conn.transaction()?;
        // `path` is UNIQUE too, so a folder registered earlier under another
        // id (for example before its id was canonicalized) made the insert
        // fail on the path constraint. The same folder can also be stored
        // under another spelling (through a symlink, with a trailing slash,
        // or with different letter case on Windows), which slipped past that
        // constraint and listed the folder twice. Move every such entry's
        // workspace links to the new id and drop the old row first.
        let stale_ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id, path FROM repos WHERE id <> ?1")?;
            let rows = stmt.query_map(rusqlite::params![repo.id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut ids = Vec::new();
            for row in rows {
                let (id, path) = row?;
                if same_folder(&path, &repo.path) {
                    ids.push(id);
                }
            }
            ids
        };
        for stale_id in &stale_ids {
            tx.execute(
                "UPDATE OR IGNORE workspace_repos SET repo_id = ?1 WHERE repo_id = ?2",
                rusqlite::params![repo.id, stale_id],
            )?;
            tx.execute(
                "DELETE FROM workspace_repos WHERE repo_id = ?1",
                rusqlite::params![stale_id],
            )?;
            tx.execute(
                "DELETE FROM repos WHERE id = ?1",
                rusqlite::params![stale_id],
            )?;
        }
        tx.execute(
            "INSERT INTO repos (id, path, display_name, last_opened_at, kind, primary_repo_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                path = excluded.path,
                display_name = excluded.display_name,
                last_opened_at = excluded.last_opened_at,
                kind = excluded.kind,
                primary_repo_id = excluded.primary_repo_id",
            rusqlite::params![
                repo.id,
                repo.path,
                repo.display_name,
                repo.last_opened_at,
                repo.kind,
                repo.primary_repo_id
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_recent(&self, limit: usize) -> Result<Vec<RegisteredRepo>, rusqlite::Error> {
        let conn = self.conn.lock().expect("registry db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, path, display_name, last_opened_at, kind, primary_repo_id
             FROM repos
             ORDER BY last_opened_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(rusqlite::params![limit as i64], |row| {
            Ok(RegisteredRepo {
                id: row.get(0)?,
                path: row.get(1)?,
                display_name: row.get(2)?,
                last_opened_at: row.get(3)?,
                kind: row.get(4)?,
                primary_repo_id: row.get(5)?,
            })
        })?;

        let mut repos = Vec::new();
        for r in rows {
            repos.push(r?);
        }
        Ok(repos)
    }

    pub fn get_repo(&self, id: &str) -> Result<Option<RegisteredRepo>, rusqlite::Error> {
        let conn = self.conn.lock().expect("registry db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, path, display_name, last_opened_at, kind, primary_repo_id
             FROM repos
             WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map(rusqlite::params![id], |row| {
            Ok(RegisteredRepo {
                id: row.get(0)?,
                path: row.get(1)?,
                display_name: row.get(2)?,
                last_opened_at: row.get(3)?,
                kind: row.get(4)?,
                primary_repo_id: row.get(5)?,
            })
        })?;

        if let Some(res) = rows.next() {
            Ok(Some(res?))
        } else {
            Ok(None)
        }
    }

    pub fn remove_repo(&self, id: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().expect("registry db mutex poisoned");
        conn.execute("DELETE FROM repos WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    }
}

/// Whether two stored paths name the same folder on disk.
///
/// Paths that still exist are compared after resolving symlinks; others are
/// compared without trailing separators. Windows paths ignore letter case,
/// as the file system does.
fn same_folder(a: &str, b: &str) -> bool {
    fn key(path: &str) -> String {
        let resolved = std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| {
                let trimmed = path.trim_end_matches(['/', '\\']);
                let kept = if trimmed.is_empty() { path } else { trimmed };
                kept.to_string()
            });
        if cfg!(windows) {
            resolved.to_lowercase()
        } else {
            resolved
        }
    }
    a == b || key(a) == key(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_in_memory_registry_crud() {
        let registry = RepoRegistry::open_in_memory().expect("open memory db");
        let repo = RegisteredRepo {
            id: "/path/to/repo1".to_string(),
            path: "/path/to/repo1".to_string(),
            display_name: "repo1".to_string(),
            last_opened_at: "2026-08-02T10:00:00Z".to_string(),
            kind: "plain".to_string(),
            primary_repo_id: None,
        };

        registry.upsert_repo(&repo).expect("upsert");

        let fetched = registry.get_repo(&repo.id).expect("get").expect("found");
        assert_eq!(fetched, repo);

        let list = registry.list_recent(10).expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].display_name, "repo1");

        registry.remove_repo(&repo.id).expect("remove");
        assert!(registry.get_repo(&repo.id).expect("get").is_none());
    }

    #[test]
    fn upsert_replaces_an_entry_for_the_same_path_under_another_id() {
        let registry = RepoRegistry::open_in_memory().expect("open memory db");
        let old = RegisteredRepo {
            id: "old-id".to_string(),
            path: "/work/repo".to_string(),
            display_name: "repo".to_string(),
            last_opened_at: "2026-08-02T10:00:00Z".to_string(),
            kind: "plain".to_string(),
            primary_repo_id: None,
        };
        registry.upsert_repo(&old).expect("first upsert");
        {
            let conn = registry.conn.lock().unwrap();
            conn.execute_batch(
                "INSERT INTO workspaces (id, name, created_at) VALUES ('ws', 'ws', 'now');
                 INSERT INTO workspace_repos (workspace_id, repo_id, added_at)
                 VALUES ('ws', 'old-id', 'now');",
            )
            .unwrap();
        }

        let new = RegisteredRepo {
            id: "new-id".to_string(),
            last_opened_at: "2026-08-03T10:00:00Z".to_string(),
            ..old.clone()
        };
        registry
            .upsert_repo(&new)
            .expect("same path under a new id must not hit the UNIQUE constraint");

        let all = registry.list_recent(10).unwrap();
        assert_eq!(all, vec![new]);
        let linked: String = registry
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT repo_id FROM workspace_repos", [], |row| row.get(0))
            .unwrap();
        assert_eq!(linked, "new-id", "workspace membership follows the repo");
    }

    #[test]
    fn upsert_replaces_an_entry_for_the_same_folder_spelled_differently() {
        let registry = RepoRegistry::open_in_memory().expect("open memory db");
        let old = RegisteredRepo {
            id: "/work/repo/".to_string(),
            path: "/work/repo/".to_string(),
            display_name: "repo".to_string(),
            last_opened_at: "2026-08-02T10:00:00Z".to_string(),
            kind: "plain".to_string(),
            primary_repo_id: None,
        };
        registry.upsert_repo(&old).unwrap();

        let new = RegisteredRepo {
            id: "/work/repo".to_string(),
            path: "/work/repo".to_string(),
            last_opened_at: "2026-08-03T10:00:00Z".to_string(),
            ..old.clone()
        };
        registry.upsert_repo(&new).unwrap();

        assert_eq!(registry.list_recent(10).unwrap(), vec![new]);
    }

    #[cfg(unix)]
    #[test]
    fn upsert_replaces_an_entry_registered_through_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("repo");
        std::fs::create_dir(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let real = real.canonicalize().unwrap();

        let registry = RepoRegistry::open_in_memory().expect("open memory db");
        let via_link = RegisteredRepo {
            id: link.to_string_lossy().into_owned(),
            path: link.to_string_lossy().into_owned(),
            display_name: "repo".to_string(),
            last_opened_at: "2026-08-02T10:00:00Z".to_string(),
            kind: "plain".to_string(),
            primary_repo_id: None,
        };
        registry.upsert_repo(&via_link).unwrap();

        let direct = RegisteredRepo {
            id: real.to_string_lossy().into_owned(),
            path: real.to_string_lossy().into_owned(),
            last_opened_at: "2026-08-03T10:00:00Z".to_string(),
            ..via_link.clone()
        };
        registry.upsert_repo(&direct).unwrap();

        assert_eq!(registry.list_recent(10).unwrap(), vec![direct]);
    }

    #[test]
    fn upsert_keeps_entries_for_different_folders() {
        let registry = RepoRegistry::open_in_memory().expect("open memory db");
        let a = RegisteredRepo {
            id: "/work/a".to_string(),
            path: "/work/a".to_string(),
            display_name: "a".to_string(),
            last_opened_at: "2026-08-02T10:00:00Z".to_string(),
            kind: "plain".to_string(),
            primary_repo_id: None,
        };
        let b = RegisteredRepo {
            id: "/work/b".to_string(),
            path: "/work/b".to_string(),
            display_name: "b".to_string(),
            ..a.clone()
        };
        registry.upsert_repo(&a).unwrap();
        registry.upsert_repo(&b).unwrap();

        assert_eq!(registry.list_recent(10).unwrap().len(), 2);
    }

    #[test]
    fn file_databases_use_wal_and_index_workspace_lookups() {
        let dir = tempfile::tempdir().unwrap();
        let registry = RepoRegistry::open(&dir.path().join("registry.db")).expect("open");
        let conn = registry.conn.lock().unwrap();

        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");

        let index: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'index' AND name = 'idx_workspace_repos_repo'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(index, 1);
    }

    #[test]
    fn test_upsert_updates_last_opened_and_ordering() {
        let registry = RepoRegistry::open_in_memory().expect("open memory db");
        let r1 = RegisteredRepo {
            id: "/repo1".to_string(),
            path: "/repo1".to_string(),
            display_name: "repo1".to_string(),
            last_opened_at: "2026-08-02T10:00:00Z".to_string(),
            kind: "plain".to_string(),
            primary_repo_id: None,
        };
        let r2 = RegisteredRepo {
            id: "/repo2".to_string(),
            path: "/repo2".to_string(),
            display_name: "repo2".to_string(),
            last_opened_at: "2026-08-02T11:00:00Z".to_string(),
            kind: "plain".to_string(),
            primary_repo_id: None,
        };

        registry.upsert_repo(&r1).unwrap();
        registry.upsert_repo(&r2).unwrap();

        let recent = registry.list_recent(10).unwrap();
        assert_eq!(recent[0].id, "/repo2");
        assert_eq!(recent[1].id, "/repo1");

        // Update r1's timestamp
        let mut r1_updated = r1.clone();
        r1_updated.last_opened_at = "2026-08-02T12:00:00Z".to_string();
        registry.upsert_repo(&r1_updated).unwrap();

        let recent_after = registry.list_recent(10).unwrap();
        assert_eq!(recent_after[0].id, "/repo1");
        assert_eq!(recent_after[1].id, "/repo2");
    }
}
