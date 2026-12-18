//! External tool servers (MCP): tools employees can call without a
//! per-call approval, servers waiting for a decision, changed definitions
//! and failing servers.
//!
//! Strings matched here (`untrusted`, `stdio`, side-effect classes) are the
//! serde forms of `aai-mcp` types; a test in `tests/mcp.rs` checks
//! them against that crate.

use super::Ctx;
use crate::error::CheckResult;
use crate::finding::{Finding, Fix, FixAction, Severity, Subject};
use crate::{ids, sql};

pub(crate) async fn run(cx: &Ctx<'_>) -> CheckResult<Vec<Finding>> {
    let mut out = Vec::new();

    let ungated: Vec<(String, String, String, String, String)> =
        sqlx::query_as(sql::MCP_UNGATED_TOOLS)
            .fetch_all(cx.pool)
            .await?;
    for (server_id, server, tool, side_effect, risk) in ungated {
        let effect = match side_effect.as_str() {
            "destructive" => "can delete or overwrite things in a way that is hard to undo",
            "external_write" => "changes things in outside systems",
            "local_write" => "changes things on this computer",
            _ => "has not been classified, so it may change anything",
        };
        out.push(
            Finding::new(
                ids::MCP_TOOL_UNGATED,
                Severity::Warn,
                format!("Employees can use \"{tool}\" from {server} without a per-call approval"),
            )
            .explain(format!(
                "This tool {effect}. Its MCP policy does not hold each call for you, so whether \
                 a call runs unattended depends only on the company's approval policy and the \
                 risk you set. Requiring approval for every call is the safe setting for tools \
                 that change things."
            ))
            .about(Subject::new(
                "mcp_tool",
                format!("{server_id}/{tool}"),
                Some(tool.clone()),
            ))
            .detail(format!("server: {server}; risk in your MCP policy: {risk}"))
            .fix(Fix::new(
                "Ask me before every call",
                FixAction::RequireMcpToolApproval { server_id, tool },
            )),
        );
    }

    let waiting: Vec<(String, String)> = sqlx::query_as(sql::MCP_LAUNCH_NOT_APPROVED)
        .fetch_all(cx.pool)
        .await?;
    for (id, name) in waiting {
        out.push(
            Finding::new(
                ids::MCP_LAUNCH_NOT_APPROVED,
                Severity::Info,
                format!("{name} is switched on but cannot start"),
            )
            .explain(
                "This server is a program on your computer. It only starts after you approve its \
                 exact command line. Review the command and approve it, or switch the server off.",
            )
            .about(Subject::new("mcp_server", id, Some(name)))
            .fix(Fix::open("Review the server", "/mcp")),
        );
    }

    let changed: Vec<(String, String, String, Option<String>)> =
        sqlx::query_as(sql::MCP_CHANGED_TOOLS)
            .fetch_all(cx.pool)
            .await?;
    for (server_id, server, tool, changed_at) in changed {
        let mut f = Finding::new(
            ids::MCP_TOOL_CHANGED,
            Severity::Info,
            format!("\"{tool}\" from {server} changed since you approved it"),
        )
        .explain(
            "The server now describes this tool differently from the version you approved. It is \
             blocked until you review the change. An unexpected change can mean the server was \
             altered.",
        )
        .about(Subject::new(
            "mcp_tool",
            format!("{server_id}/{tool}"),
            Some(tool),
        ))
        .fix(Fix::open("Review the change", "/mcp"));
        if let Some(at) = changed_at {
            f = f.detail(format!("changed at {at}"));
        }
        out.push(f);
    }

    let failing: Vec<(String, String, String, Option<String>)> =
        sqlx::query_as(sql::MCP_FAILING_SERVERS)
            .fetch_all(cx.pool)
            .await?;
    for (id, name, error_at, connected_at) in failing {
        // The error text came from the server; it is shown on the MCP screen
        // as untrusted text, not repeated here.
        out.push(
            Finding::new(
                ids::MCP_SERVER_FAILING,
                Severity::Warn,
                format!("{name} is failing"),
            )
            .explain(
                "The last attempt to use this server failed and it has not connected since. \
                 Employees that rely on it cannot finish their work. The MCP screen shows the error.",
            )
            .about(Subject::new("mcp_server", id, Some(name)))
            .detail(format!("last error at {error_at}"))
            .detail(match connected_at {
                Some(at) => format!("last connected at {at}"),
                None => "never connected".to_string(),
            })
            .fix(Fix::open("Open MCP servers", "/mcp")),
        );
    }
    Ok(out)
}
