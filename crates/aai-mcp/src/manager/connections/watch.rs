//! Following a connection's events.

use super::*;

/// Follow one connection's events: resync tools when the list changes, and
/// record the crash when the connection ends on its own.
pub(super) async fn watch(
    inner: Weak<Inner>,
    server_id: McpServerId,
    conn: Weak<Connection>,
    mut events: broadcast::Receiver<ServerEvent>,
) {
    loop {
        let event = events.recv().await;
        let Some(inner) = inner.upgrade() else { break };
        let manager = McpManager { inner };
        match event {
            // After lagging we cannot know what was missed, so assume the list changed.
            Ok(ServerEvent::ToolsListChanged) | Err(broadcast::error::RecvError::Lagged(_)) => {
                // Only this live connection is resynced; a dead one is never restarted from here.
                let Some(conn) = conn.upgrade() else { break };
                let slot = manager.inner.slot(server_id);
                let outcome = match manager.get_server(server_id).await {
                    Ok(server) => manager
                        .sync_tools_on(&server, &slot, &conn)
                        .await
                        .map(|_| ()),
                    Err(error) => Err(error),
                };
                if let Err(error) = outcome {
                    tracing::warn!(%error, server = %server_id, "refreshing MCP tools after a change notification failed");
                }
            }
            Ok(ServerEvent::Closed { reason }) => {
                if let Some(conn) = conn.upgrade() {
                    let slot = manager.inner.slot(server_id);
                    manager.note_crash(server_id, &slot, &conn, &reason).await;
                }
                break;
            }
            Ok(ServerEvent::SubscriptionEnded { reason }) => {
                tracing::debug!(server = %server_id, %reason, "MCP change notifications ended; the tool list is refreshed on a timer instead");
            }
            Ok(_) => {}
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}
