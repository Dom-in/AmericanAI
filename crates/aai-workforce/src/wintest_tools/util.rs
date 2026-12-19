//! Shared helpers of the application-testing tools: errors, paths, arguments, windows and keys.

use super::Session;
use aai_core::RiskLevel;
use aai_tasks::TaskError;
use aai_tools::{Effect, ExecEnvironment, ResourceLimits, ToolDescriptor, ToolError};
use aai_wintest::{ExitInfo, WinTestError, WindowInfo, window};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub(super) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(super) fn wt_error(e: WinTestError) -> ToolError {
    match e {
        WinTestError::Cancelled => ToolError::Cancelled,
        WinTestError::Invalid(_) | WinTestError::InvalidSelector { .. } => {
            ToolError::InvalidArguments(e.to_string())
        }
        WinTestError::Unsupported(what) => ToolError::Execution(format!(
            "application testing needs Windows: {what} is not available on this platform"
        )),
        other => ToolError::Execution(other.to_string()),
    }
}

pub(super) fn task_error(e: TaskError) -> ToolError {
    match e {
        TaskError::NotFound { entity, id } => ToolError::NotFound { entity, id },
        TaskError::NotAuthorised(m) => ToolError::PolicyDenied(m),
        TaskError::Invalid(m) => ToolError::InvalidArguments(m),
        other => ToolError::Execution(other.to_string()),
    }
}

pub(super) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ToolError::Panicked(e.to_string()))?
}

/// The path without the `\\?\` prefix `canonicalize` adds on Windows.
pub(super) fn plain(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    p
}

pub(super) fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

pub(super) fn is_exe(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}

pub(super) fn canonical_exe(p: &Path) -> Result<PathBuf, ToolError> {
    let canonical = std::fs::canonicalize(p)
        .map_err(|e| ToolError::InvalidArguments(format!("{}: {e}", p.display())))?;
    if !canonical.is_file() {
        return Err(ToolError::InvalidArguments(format!(
            "{} is not a file",
            p.display()
        )));
    }
    let canonical = plain(canonical);
    if !is_exe(&canonical) {
        return Err(ToolError::InvalidArguments(format!(
            "{} is not an .exe; only executables are launched (no scripts, shortcuts or documents)",
            canonical.display()
        )));
    }
    Ok(canonical)
}

pub(super) fn safe_name(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    if out.is_empty() { "shot".into() } else { out }
}

pub(super) fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidArguments(format!("missing string argument {key:?}")))
}

pub(super) fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn descriptor(
    id: &str,
    name: &str,
    description: &str,
    input_schema: Value,
    output_description: &str,
    permission: &str,
    timeout: Duration,
    risk: RiskLevel,
    effect: Effect,
) -> ToolDescriptor {
    ToolDescriptor {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        input_schema,
        output_description: output_description.to_string(),
        permission: permission.to_string(),
        environment: ExecEnvironment::Process,
        timeout,
        limits: ResourceLimits {
            max_output_bytes: 64 * 1024,
            max_input_bytes: 64 * 1024,
        },
        risk,
        effect,
        version: "1.0.0".to_string(),
    }
}

/// Every visible top-level window of the session's job, the root process first.
pub(super) fn session_windows(s: &Session) -> Result<Vec<WindowInfo>, ToolError> {
    let mut pids = vec![s.process.pid()];
    pids.extend(s.process.child_pids().map_err(wt_error)?);
    let all = window::list_top_level().map_err(wt_error)?;
    let mut out: Vec<WindowInfo> = Vec::new();
    for pid in pids {
        out.extend(
            all.iter()
                .filter(|w| w.pid == pid && w.visible && !w.bounds.is_empty())
                .cloned(),
        );
    }
    Ok(out)
}

fn main_window_of(windows: &[WindowInfo]) -> Option<WindowInfo> {
    let unowned = || windows.iter().filter(|w| !w.owned);
    unowned()
        .find(|w| !w.title.is_empty())
        .or_else(|| unowned().next())
        .cloned()
}

/// The window to work on: one whose title contains `title` (case-insensitive),
/// or the application's main window.
pub(super) fn pick_window(s: &Session, title: Option<&str>) -> Result<WindowInfo, ToolError> {
    let windows = session_windows(s)?;
    if let Some(t) = title {
        let t = t.to_lowercase();
        return windows
            .iter()
            .find(|w| w.title.to_lowercase().contains(&t))
            .cloned()
            .ok_or_else(|| {
                ToolError::Execution(format!(
                    "{} has no visible window whose title contains {t:?}; its windows: {}",
                    s.id,
                    window_list(&windows)
                ))
            });
    }
    let cached = *lock(&s.main);
    if let Some(h) = cached
        && let Some(w) = windows.iter().find(|w| w.handle == h)
    {
        return Ok(w.clone());
    }
    let found = main_window_of(&windows).ok_or_else(|| match s.process.try_exit() {
        Ok(Some(exit)) => ToolError::Execution(format!(
            "{} is no longer running ({})",
            s.id,
            describe_exit(&exit)
        )),
        _ => ToolError::Execution(format!("{} has no visible window right now", s.id)),
    })?;
    *lock(&s.main) = Some(found.handle);
    Ok(found)
}

pub(super) fn window_list(windows: &[WindowInfo]) -> String {
    if windows.is_empty() {
        return "none".into();
    }
    windows
        .iter()
        .map(|w| format!("{:?}{}", w.title, if w.owned { " (dialog)" } else { "" }))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn describe_exit(exit: &ExitInfo) -> String {
    if exit.terminated_by_harness {
        format!("ended by the harness, exit code {:#x}", exit.code)
    } else if exit.crashed() {
        format!(
            "CRASHED or failed, exit code {:#x} ({:?})",
            exit.code, exit.kind
        )
    } else {
        format!("exited normally, exit code {}", exit.code)
    }
}

pub(super) fn key_code(name: &str) -> Option<u16> {
    Some(match name {
        "enter" => 0x0D,
        "tab" => 0x09,
        "escape" => 0x1B,
        "space" => 0x20,
        "backspace" => 0x08,
        "delete" => 0x2E,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "home" => 0x24,
        "end" => 0x23,
        "page_up" => 0x21,
        "page_down" => 0x22,
        f if f.starts_with('f') => {
            let n: u16 = f[1..].parse().ok()?;
            if !(1..=12).contains(&n) {
                return None;
            }
            0x6F + n
        }
        _ => return None,
    })
}

pub(super) const KEYS: [&str; 26] = [
    "enter",
    "tab",
    "escape",
    "space",
    "backspace",
    "delete",
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "page_up",
    "page_down",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
];

pub(super) const ACTIONS: [&str; 10] = [
    "click",
    "set_text",
    "type",
    "key",
    "toggle",
    "select",
    "expand",
    "collapse",
    "scroll_into_view",
    "read_text",
];
