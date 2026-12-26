use std::path::Path;

use super::to_ipc_error;
use crate::core::worktree::{
    add_worktree as core_add_worktree, list_worktrees as core_list_worktrees,
    remove_worktree as core_remove_worktree, WorktreeInfo,
};

#[tauri::command]
pub fn get_worktrees(repo_path: String) -> Result<Vec<WorktreeInfo>, String> {
    core_list_worktrees(Path::new(&repo_path)).map_err(to_ipc_error)
}

#[tauri::command]
pub fn add_worktree(
    repo_path: String,
    worktree_path: String,
    branch: String,
    create_branch: bool,
) -> Result<WorktreeInfo, String> {
    core_add_worktree(
        Path::new(&repo_path),
        Path::new(&worktree_path),
        &branch,
        create_branch,
    )
    .map_err(to_ipc_error)
}

#[tauri::command]
pub fn remove_worktree(
    repo_path: String,
    worktree_path: String,
    force: bool,
) -> Result<(), String> {
    core_remove_worktree(Path::new(&repo_path), Path::new(&worktree_path), force)
        .map_err(to_ipc_error)
}
