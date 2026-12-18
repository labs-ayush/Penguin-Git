use tauri::State;

use crate::core::repo::AppState;
use crate::core::repo_registry::RegisteredRepo;
use crate::core::workspace::LocalWorkspace;

/// Checks that `id` has the shape `create_workspace` gives every workspace,
/// "ws_" followed by a UUID in its 32-character simple form, before it reaches
/// the database.
fn validate_workspace_id(id: &str) -> Result<(), String> {
    let valid = id
        .strip_prefix("ws_")
        .is_some_and(|rest| rest.len() == 32 && uuid::Uuid::parse_str(rest).is_ok());
    if valid {
        Ok(())
    } else {
        Err("Invalid workspace id".to_string())
    }
}

#[tauri::command]
pub fn create_workspace(
    name: String,
    state: State<'_, AppState>,
) -> Result<LocalWorkspace, String> {
    state
        .registry
        .create_workspace(&name)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn rename_workspace(
    id: String,
    new_name: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    validate_workspace_id(&id)?;
    state
        .registry
        .rename_workspace(&id, &new_name)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_workspace(id: String, state: State<'_, AppState>) -> Result<(), String> {
    validate_workspace_id(&id)?;
    state
        .registry
        .delete_workspace(&id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_workspaces(state: State<'_, AppState>) -> Result<Vec<LocalWorkspace>, String> {
    state.registry.list_workspaces().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_repo_to_workspace(
    workspace_id: String,
    repo_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    validate_workspace_id(&workspace_id)?;
    state
        .registry
        .add_repo_to_workspace(&workspace_id, &repo_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_repo_from_workspace(
    workspace_id: String,
    repo_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    validate_workspace_id(&workspace_id)?;
    state
        .registry
        .remove_repo_from_workspace(&workspace_id, &repo_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_workspace_repos(
    workspace_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<RegisteredRepo>, String> {
    validate_workspace_id(&workspace_id)?;
    state
        .registry
        .list_workspace_repos(&workspace_id)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_ids_create_workspace_makes() {
        let id = format!("ws_{}", uuid::Uuid::new_v4().simple());
        assert_eq!(validate_workspace_id(&id), Ok(()));
    }

    #[test]
    fn refuses_anything_else() {
        let hyphenated = format!("ws_{}", uuid::Uuid::new_v4());
        for id in [
            "",
            "ws_",
            "ws_not-a-uuid",
            "4f1c2b0e9d8a4c3b8e7f6a5b4c3d2e1f",
            hyphenated.as_str(),
            "ws_4f1c2b0e9d8a4c3b8e7f6a5b4c3d2e1f' OR 1=1 --",
        ] {
            assert!(validate_workspace_id(id).is_err(), "accepted {id:?}");
        }
    }
}
