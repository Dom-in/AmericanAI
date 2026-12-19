//! `app.screenshot`.

use super::util::{blocking, descriptor, lock, opt_str, pick_window, safe_name, wt_error};
use super::{APP_CONTROL, Captured, WintestToolset};
use aai_core::RiskLevel;
use aai_tools::{Effect, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use aai_wintest::capture;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

// ---- app.screenshot ---------------------------------------------------------------------

pub(super) struct AppScreenshot {
    descriptor: ToolDescriptor,
    set: WintestToolset,
}

impl AppScreenshot {
    pub(super) fn new(set: WintestToolset) -> Self {
        let descriptor = descriptor(
            "app.screenshot",
            "Screenshot application window",
            "Capture one window of an application you launched (never the rest of the screen) as a PNG kept as test \
             evidence, pinned by its SHA-256. Returns an evidence_id to attach with test.record_evidence.",
            json!({
                "type": "object",
                "required": ["app_id"],
                "additionalProperties": false,
                "properties": {
                    "app_id": {"type": "string", "maxLength": 64},
                    "window": {"type": "string", "maxLength": 200, "description": "Part of the title of the window (default: the main window)."},
                    "label": {"type": "string", "maxLength": 120, "description": "What the screenshot shows, e.g. \"after saving\"."}
                }
            }),
            "The evidence_id, file, size and SHA-256 of the screenshot.",
            APP_CONTROL,
            Duration::from_secs(30),
            RiskLevel::Low,
            Effect::Write,
        );
        Self { descriptor, set }
    }
}

#[async_trait]
impl Tool for AppScreenshot {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        self.set.stopped(ctx)?;
        let session = self.set.session(ctx, &args)?;
        self.set.spend_action(ctx, true)?;
        let label = opt_str(&args, "label").unwrap_or("screenshot").to_string();
        let title = opt_str(&args, "window").map(str::to_string);
        let evidence_id = self.set.next_id("shot");
        let dir = self
            .set
            .inner
            .evidence_root
            .join(
                ctx.company_id
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "unassigned".into()),
            )
            .join(ctx.run_id.to_string());
        let path = dir.join(format!("{evidence_id}-{}.png", safe_name(&label)));
        let app_id = session.id.clone();
        let (saved, sha256, window_title) = blocking(move || {
            let w = pick_window(&session, title.as_deref())?;
            let image = capture::capture_window(w.handle).map_err(wt_error)?;
            let saved = image.save_png(&path).map_err(wt_error)?;
            let (sha256, _) = aai_wintest::evidence::sha256_file(&saved.path).map_err(wt_error)?;
            Ok((saved, sha256, w.title))
        })
        .await?;
        let captured = Captured {
            id: evidence_id.clone(),
            app_id,
            path: saved.path.clone(),
            sha256: sha256.clone(),
            size_bytes: saved.size_bytes,
            label: label.clone(),
            width: saved.width,
            height: saved.height,
            captured_at: aai_core::now(),
        };
        lock(&self.set.inner.runs)
            .entry(ctx.run_id)
            .or_default()
            .evidence
            .insert(evidence_id.clone(), captured.clone());
        Ok(ToolOutput::text(format!(
            "Saved screenshot {evidence_id} of window {window_title:?} ({}x{} px, {} bytes, sha256 {sha256}). \
             Attach it to your task with test.record_evidence.",
            captured.width, captured.height, captured.size_bytes
        ))
        .with_data(json!({
            "evidence_id": evidence_id,
            "path": captured.path,
            "sha256": sha256,
            "width": captured.width,
            "height": captured.height,
            "captured_at": captured.captured_at,
        }))
        .untrusted())
    }
}
