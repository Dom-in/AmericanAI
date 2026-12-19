//! `app.act`.

use super::util::{
    ACTIONS, KEYS, blocking, describe_exit, descriptor, key_code, opt_str, pick_window, str_arg,
    wt_error,
};
use super::{APP_CONTROL, WintestToolset};
use aai_core::RiskLevel;
use aai_tools::{CallAssessment, Effect, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use aai_wintest::{Selector, input, uia};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

// ---- app.act ----------------------------------------------------------------------------

pub(super) struct AppAct {
    descriptor: ToolDescriptor,
    set: WintestToolset,
}

impl AppAct {
    pub(super) fn new(set: WintestToolset) -> Self {
        let descriptor = descriptor(
            "app.act",
            "Act on application UI",
            "Do one thing to one element of an application you launched, found by `selector` (see app.inspect): \
             `click` (press a button/menu item/link), `set_text` (replace an edit box's text with `text`), `type` \
             (type `text` into the element's own window), `key` (press `key` in the element's window), `toggle`, \
             `select`, `expand`, `collapse`, `scroll_into_view`, `read_text`. Waits up to `wait_ms` for the element \
             to appear. Input goes to the element only - never to the person's keyboard focus - so applications \
             that read raw input (most games) may ignore it. Reports if the application exited.",
            json!({
                "type": "object",
                "required": ["app_id", "action", "selector"],
                "additionalProperties": false,
                "properties": {
                    "app_id": {"type": "string", "maxLength": 64},
                    "action": {"type": "string", "enum": ACTIONS},
                    "selector": {"type": "string", "minLength": 1, "maxLength": 500},
                    "text": {"type": "string", "maxLength": 10000},
                    "key": {"type": "string", "enum": KEYS},
                    "window": {"type": "string", "maxLength": 200, "description": "Part of the title of the window (default: the main window)."},
                    "wait_ms": {"type": "integer", "minimum": 0, "maximum": 15000}
                }
            }),
            "What was done and to which element (untrusted application text).",
            APP_CONTROL,
            Duration::from_secs(45),
            RiskLevel::Medium,
            Effect::External,
        );
        Self { descriptor, set }
    }
}

#[async_trait]
impl Tool for AppAct {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let action = str_arg(args, "action")?;
        match action {
            "set_text" | "type" if args.get("text").and_then(Value::as_str).is_none() => {
                return Err(ToolError::InvalidArguments(format!(
                    "action {action} needs `text`"
                )));
            }
            "key" if args.get("key").and_then(Value::as_str).is_none() => {
                return Err(ToolError::InvalidArguments("action key needs `key`".into()));
            }
            _ => {}
        }
        Ok(CallAssessment {
            risk: RiskLevel::Medium,
            extra_permissions: Vec::new(),
            summary: format!(
                "{action} on {} in {}",
                str_arg(args, "selector")?,
                str_arg(args, "app_id")?
            ),
        })
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        self.set.stopped(ctx)?;
        let session = self.set.session(ctx, &args)?;
        let selector = Selector::parse(str_arg(&args, "selector")?).map_err(wt_error)?;
        let action = str_arg(&args, "action")?.to_string();
        let text = args.get("text").and_then(Value::as_str).map(str::to_string);
        let key = match action.as_str() {
            "key" => Some(
                key_code(str_arg(&args, "key")?)
                    .ok_or_else(|| ToolError::InvalidArguments("unknown key".into()))?,
            ),
            _ => None,
        };
        let title = opt_str(&args, "window").map(str::to_string);
        let wait =
            Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(3000));
        self.set.spend_action(ctx, false)?;
        let text_out = blocking(move || {
            let w = pick_window(&session, title.as_deref())?;
            let element = uia::wait_for_element(w.handle, &selector, wait).map_err(wt_error)?;
            let needs_text = || {
                text.clone()
                    .ok_or_else(|| ToolError::InvalidArguments(format!("action {action} needs `text`")))
            };
            let own_window = || {
                element.native_window.ok_or_else(|| {
                    ToolError::Execution(format!(
                        "{} has no window of its own to receive input; use set_text or click instead",
                        element.describe()
                    ))
                })
            };
            let done = match action.as_str() {
                "click" => {
                    let a = uia::invoke(w.handle, &selector).map_err(wt_error)?;
                    format!("Clicked {} via {}.", a.element.describe(), a.via)
                }
                "set_text" => {
                    let a = uia::set_value(w.handle, &selector, &needs_text()?).map_err(wt_error)?;
                    format!("Set the text of {} via {}.", a.element.describe(), a.via)
                }
                "type" => {
                    let t = needs_text()?;
                    input::post_text(own_window()?, &t).map_err(wt_error)?;
                    format!("Typed {} character(s) into {}.", t.chars().count(), element.describe())
                }
                "key" => {
                    let target = element.native_window.unwrap_or(w.handle);
                    input::post_key(target, key.unwrap_or_default()).map_err(wt_error)?;
                    format!("Pressed the key in {}.", element.describe())
                }
                "toggle" => {
                    let a = uia::toggle(w.handle, &selector).map_err(wt_error)?;
                    format!("Toggled {} via {}.", a.element.describe(), a.via)
                }
                "select" => {
                    let a = uia::select(w.handle, &selector).map_err(wt_error)?;
                    format!("Selected {}.", a.element.describe())
                }
                "expand" => {
                    let a = uia::expand(w.handle, &selector).map_err(wt_error)?;
                    format!("Expanded {}.", a.element.describe())
                }
                "collapse" => {
                    let a = uia::collapse(w.handle, &selector).map_err(wt_error)?;
                    format!("Collapsed {}.", a.element.describe())
                }
                "scroll_into_view" => {
                    let a = uia::scroll_into_view(w.handle, &selector).map_err(wt_error)?;
                    format!("Scrolled {} into view.", a.element.describe())
                }
                "read_text" => {
                    let t = uia::read_text(w.handle, &selector).map_err(wt_error)?;
                    format!("Text of {}: {t:?}", element.describe())
                }
                other => {
                    return Err(ToolError::InvalidArguments(format!("unknown action {other}")));
                }
            };
            let mut out = done;
            // Give the application a moment, then report if the action ended it.
            if let Ok(Some(exit)) = session.process.wait_exit(Duration::from_millis(150)) {
                out.push_str(&format!(
                    "\nThe application is no longer running: {}.",
                    describe_exit(&exit)
                ));
            }
            Ok(out)
        })
        .await?;
        Ok(ToolOutput::text(text_out).untrusted())
    }
}
