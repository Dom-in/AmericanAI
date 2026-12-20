//! Built-in tools: files, processes, builds, web and system inspection.

pub mod cargo;
pub mod fs;
pub mod http;
pub mod ignore;
pub mod search;
pub mod shell;
pub mod shell_policy;
pub mod toolchains;

use crate::descriptor::{Effect, ExecEnvironment, ResourceLimits, ToolDescriptor};
use crate::error::ToolError;
use crate::registry::ToolRegistry;
use aai_core::RiskLevel;
use serde_json::Value;
use std::time::Duration;

pub use shell_policy::{CommandClass, ProgramRule, ProjectFacts, Routine, ShellPolicy};

/// Configuration for the built-in tool set.
#[derive(Debug, Clone, Default)]
pub struct BuiltinConfig {
    /// Which commands `shell.run` treats as routine, elevated or forbidden.
    pub shell_policy: ShellPolicy,
    /// The owner's extra patterns for the destructive-command guard.
    pub guard_extras: shell_policy::destructive::GuardExtras,
}

/// Register every built-in tool. See each module for ids, permissions and risk.
pub fn register_builtins(
    registry: &mut ToolRegistry,
    config: BuiltinConfig,
) -> Result<(), ToolError> {
    registry.register(fs::ReadFile::new())?;
    registry.register(fs::ListDir::new())?;
    registry.register(search::SearchFiles::new())?;
    registry.register(fs::WriteFile::new())?;
    registry.register(fs::EditFile::new())?;
    registry.register(fs::DeleteFile::new())?;
    registry.register(fs::MoveFile::new())?;
    let trust_project_builds = config.shell_policy.trust_project_builds;
    registry.register(shell::ShellRun::with_guard(
        config.shell_policy,
        config.guard_extras,
    ))?;
    for kind in cargo::CargoKind::ALL {
        registry.register(cargo::CargoTool::with_trust(kind, trust_project_builds))?;
    }
    registry.register(http::HttpFetch::new())?;
    registry.register(toolchains::DetectToolchains::new())?;
    Ok(())
}

/// Shorthand for the descriptors of built-in tools (default limits, version 1.0.0).
#[allow(clippy::too_many_arguments)]
pub(crate) fn describe(
    id: &str,
    name: &str,
    description: &str,
    input_schema: Value,
    output_description: &str,
    permission: &str,
    environment: ExecEnvironment,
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
        environment,
        timeout,
        limits: ResourceLimits::default(),
        risk,
        effect,
        version: "1.0.0".to_string(),
    }
}

// Argument accessors. The gatekeeper has already validated types against the
// schema; these still return errors rather than assuming, so a tool called
// outside the gatekeeper (tests, future callers) cannot panic.

pub(crate) fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidArguments(format!("missing string argument {key:?}")))
}

pub(crate) fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

pub(crate) fn opt_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

pub(crate) fn opt_u64(args: &Value, key: &str) -> Option<u64> {
    let v = args.get(key)?;
    v.as_u64().or_else(|| {
        v.as_f64()
            .filter(|f| *f >= 0.0 && f.fract() == 0.0)
            .map(|f| f as u64)
    })
}

pub(crate) fn str_list(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Run blocking filesystem work off the async executor, keeping panics contained.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    match tokio::task::spawn_blocking(f).await {
        Ok(result) => result,
        Err(e) if e.is_panic() => Err(ToolError::Panicked("blocking tool task panicked".into())),
        Err(e) => Err(ToolError::Execution(format!(
            "blocking tool task failed: {e}"
        ))),
    }
}
