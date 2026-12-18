use rmcp::ServiceExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, AsyncReadExt};
use tokio::net::UnixListener;

use crate::core::mcp_event::{get_event_bus, get_mcp_socket_path, McpMutationEvent};
use crate::core::mcp_server::PenguinMcpServer;
use crate::core::repo::AppState;

pub static EMBEDDED_MCP_ENABLED: AtomicBool = AtomicBool::new(false);

/// Event emitted to frontend when an MCP tool mutates a repository.
pub const MCP_EVENT: &str = "mcp-event";
/// Repository changed event trigger for live GUI refresh.
pub const REPO_CHANGED_EVENT: &str = "repo-changed";

pub fn is_embedded_enabled() -> bool {
    EMBEDDED_MCP_ENABLED.load(Ordering::Relaxed)
}

pub fn set_embedded_enabled(enabled: bool) {
    EMBEDDED_MCP_ENABLED.store(enabled, Ordering::Relaxed);
}

/// Spawns the Unix domain socket listener and in-process broadcast channel listener for MCP events.
pub fn start_mcp_event_listeners(app_handle: AppHandle) {
    let app = Arc::new(app_handle);

    // 1. In-process broadcast listener (embedded mode)
    let app_broadcast = Arc::clone(&app);
    let mut rx = get_event_bus().subscribe();
    tauri::async_runtime::spawn(async move {
        while let Ok(event) = rx.recv().await {
            emit_mcp_event(&app_broadcast, &event.tool, &event.repo_path);
        }
    });

    // 2. Standalone IPC / Embedded MCP Server over Unix domain socket
    let app_socket = Arc::clone(&app);
    tauri::async_runtime::spawn(async move {
        let socket_path = get_mcp_socket_path();
        // Clean up any existing socket file from previous runs
        let _ = std::fs::remove_file(&socket_path);

        if let Ok(listener) = UnixListener::bind(&socket_path) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(metadata) = std::fs::metadata(&socket_path) {
                    let mut perms = metadata.permissions();
                    perms.set_mode(0o700);
                    let _ = std::fs::set_permissions(&socket_path, perms);
                }
            }
            loop {
                if let Ok((stream, _)) = listener.accept().await {
                    let app_conn = Arc::clone(&app_socket);
                    tokio::spawn(async move {
                        let mut reader = tokio::io::BufReader::new(stream);
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.is_ok() && !line.trim().is_empty() {
                            if !line.contains("\"jsonrpc\"") {
                                if let Ok(event) = serde_json::from_str::<McpMutationEvent>(&line) {
                                    emit_mcp_event(&app_conn, &event.tool, &event.repo_path);
                                    return;
                                }
                            }

                            if is_embedded_enabled() {
                                let remaining_buffered = reader.buffer().to_vec();
                                let stream = reader.into_inner();
                                let (read_half, write_half) = stream.into_split();
                                let chained_read = std::io::Cursor::new(line.into_bytes())
                                    .chain(std::io::Cursor::new(remaining_buffered))
                                    .chain(read_half);
                                let server = PenguinMcpServer::new();
                                let _ = server.serve((chained_read, write_half)).await;
                            } else if let Some(reply) = disabled_server_reply(&line) {
                                // Answer instead of hanging up silently, so the
                                // client can tell the user what to switch on.
                                use tokio::io::AsyncWriteExt;
                                let mut stream = reader.into_inner();
                                let _ = stream.write_all(reply.as_bytes()).await;
                                let _ = stream.shutdown().await;
                            }
                        }
                    });
                }
            }
        }
    });
}

/// The JSON-RPC error sent back for a request that arrives while the built-in
/// MCP server is switched off. Notifications (no `id`) get no reply, as
/// JSON-RPC requires; a line that isn't JSON-RPC at all gets none either.
pub(crate) fn disabled_server_reply(line: &str) -> Option<String> {
    let request: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let id = request.get("id")?.clone();
    let reply = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": -32000,
            "message": "Penguin Git's built-in MCP server is turned off. Turn it on in Penguin Git's settings, then try again."
        }
    });
    Some(format!("{reply}\n"))
}

fn emit_mcp_event(app: &AppHandle, tool: &str, repo_path: &str) {
    let payload = serde_json::json!({
        "tool": tool,
        "repo_path": repo_path,
        "toast": format!("MCP: committed via {}", tool),
    });

    let _ = app.emit(MCP_EVENT, &payload);

    let repo_id = if let Some(state) = app.try_state::<AppState>() {
        if let Ok(canon_path) = std::fs::canonicalize(repo_path) {
            let repos = state.list();
            repos
                .iter()
                .find(|r| {
                    std::fs::canonicalize(&r.path)
                        .map(|p| p == canon_path)
                        .unwrap_or(false)
                })
                .map(|r| r.id.0.clone())
                .unwrap_or_else(|| repo_path.to_string())
        } else {
            repo_path.to_string()
        }
    } else {
        repo_path.to_string()
    };

    let _ = app.emit(
        REPO_CHANGED_EVENT,
        &serde_json::json!({ "repoId": repo_id }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_to_the_disabled_server_gets_an_error_reply() {
        let reply =
            disabled_server_reply(r#"{"jsonrpc":"2.0","id":7,"method":"initialize","params":{}}"#)
                .expect("a request with an id must be answered");
        let value: serde_json::Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(value["id"], 7);
        assert_eq!(value["error"]["code"], -32000);
        assert!(value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("turned off"));
    }

    #[test]
    fn notifications_and_garbage_get_no_reply() {
        assert!(
            disabled_server_reply(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );
        assert!(disabled_server_reply("not json").is_none());
    }
}
