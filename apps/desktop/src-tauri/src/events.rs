//! Bridges the in-process event bus to the webview.

use aai_core::EventBus;
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast::error::RecvError;

/// Every domain event, as published.
pub const EVENT: &str = "aai://event";
/// The forwarder fell behind and events were dropped; the UI should refetch everything.
pub const EVENTS_LAGGED: &str = "aai://events-lagged";

pub fn forward(app: AppHandle, bus: &EventBus) {
    let mut rx = bus.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if let Err(e) = app.emit(EVENT, &event) {
                        tracing::warn!(error = %e, kind = ?event.kind, "could not forward event to the webview");
                    }
                }
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "event forwarder lagged; asking the UI to resynchronise");
                    if let Err(e) = app.emit(EVENTS_LAGGED, missed) {
                        tracing::warn!(error = %e, "could not notify the webview of dropped events");
                    }
                }
                Err(RecvError::Closed) => break,
            }
        }
    });
}
