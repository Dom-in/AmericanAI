//! Export of skill assignments, automations and MCP server definitions.

use super::Ctx;
use super::automation::scrub_spec;
use crate::error::BundleResult;
use crate::model::{
    AutomationDef, McpServerDef, McpTransportDef, NamedFill, PlaceholderKind, ScopeDef, SkillDef,
    ValueDef,
};
use crate::scrub::{looks_like_local_path, looks_secret, looks_secret_strict, sensitive_name};
use crate::services::BundleServices;
use aai_automation::WorkflowFilter;
use aai_core::id::CompanyId;
use aai_mcp::{HttpAuth, McpServer, McpTransport, SecretTemplate, StdioConfig, TemplatePart};
use aai_skills::Scope;
use std::collections::HashMap;

impl BundleServices {
    pub(super) async fn export_skills(&self, ctx: &mut Ctx) -> BundleResult<Vec<SkillDef>> {
        let Some(skills) = &self.skills else {
            ctx.notes
                .push("skills were not exported: the skills subsystem was not provided".into());
            return Ok(Vec::new());
        };
        let packages: HashMap<String, Option<String>> = skills
            .list_packages()
            .await?
            .into_iter()
            .map(|p| (p.id, p.active_version))
            .collect();
        let mut hashes: HashMap<(String, String), String> = HashMap::new();
        let mut out = Vec::new();
        for a in skills.assignments(None).await? {
            let scope = match &a.scope {
                Scope::Company(id) if *id == ctx.keys.company_id => ScopeDef::Company,
                Scope::Department(id) => match ctx.keys.departments.get(id) {
                    Some(k) => ScopeDef::Department(k.clone()),
                    None => continue,
                },
                Scope::Employee(id) => match ctx.keys.employees.get(id) {
                    Some(k) => ScopeDef::Employee(k.clone()),
                    None => continue,
                },
                Scope::Global | Scope::Company(_) => continue,
            };
            let package_id = a.skill.package_id.clone();
            let version = packages.get(&package_id).cloned().flatten();
            let content_sha256 = match &version {
                Some(v) => {
                    let cache_key = (package_id.clone(), v.clone());
                    if let Some(h) = hashes.get(&cache_key) {
                        Some(h.clone())
                    } else {
                        let pv = skills.version(&package_id, v).await?;
                        let h = pv.approved_hash.unwrap_or(pv.content_hash);
                        hashes.insert(cache_key, h.clone());
                        Some(h)
                    }
                }
                None => None,
            };
            out.push(SkillDef {
                package_id,
                skill: a.skill.name.clone(),
                package_version: version,
                content_sha256,
                scope,
                enabled_at_source: a.enabled,
            });
        }
        Ok(out)
    }

    pub(super) async fn export_automations(
        &self,
        ctx: &mut Ctx,
        company: CompanyId,
    ) -> BundleResult<Vec<AutomationDef>> {
        let Some(automation) = &self.automation else {
            ctx.notes.push(
                "automations were not exported: the automation subsystem was not provided".into(),
            );
            return Ok(Vec::new());
        };
        let filter = WorkflowFilter {
            company: Some(company),
            ..WorkflowFilter::default()
        };
        let mut out = Vec::new();
        for (i, wf) in automation.list(&filter).await?.into_iter().enumerate() {
            let key = format!("a{}", i + 1);
            let spec = scrub_spec(ctx, &key, &wf.spec)?;
            let name = ctx.text(&format!("automation {key} name"), &wf.spec.name);
            out.push(AutomationDef { key, name, spec });
        }
        Ok(out)
    }

    pub(super) async fn export_mcp(&self, ctx: &mut Ctx) -> BundleResult<Vec<McpServerDef>> {
        let Some(mcp) = &self.mcp else {
            ctx.notes
                .push("MCP servers were not exported: the MCP subsystem was not provided".into());
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for server in mcp.list_servers().await? {
            let employees: Vec<String> = server
                .scope
                .employees
                .iter()
                .filter_map(|e| ctx.keys.employees.get(e).cloned())
                .collect();
            let for_company =
                server.scope.everyone || server.scope.companies.contains(&ctx.keys.company_id);
            if !for_company && employees.is_empty() {
                continue;
            }
            let key = format!("m{}", out.len() + 1);
            out.push(mcp_def(ctx, key, &server, for_company, employees));
        }
        Ok(out)
    }
}

fn mcp_def(
    ctx: &mut Ctx,
    key: String,
    server: &McpServer,
    for_company: bool,
    employees: Vec<String>,
) -> McpServerDef {
    let name = ctx.text(&format!("MCP server {key} name"), &server.name);
    let transport = match &server.transport {
        McpTransport::Stdio(c) => stdio_def(ctx, &key, &name, c),
        McpTransport::Http(c) => {
            let url = if url_is_shareable(&c.url) {
                ValueDef::Text(c.url.clone())
            } else {
                ValueDef::Fill(ctx.placeholders.add(
                    &key,
                    PlaceholderKind::Url,
                    format!(
                        "address of MCP server \"{name}\" (it carried credentials or parameters)"
                    ),
                    true,
                ))
            };
            let headers = c
                .headers
                .iter()
                .map(|(h, value)| named_fill(ctx, &key, &name, "header", h, value))
                .collect();
            let bearer_token = match &c.auth {
                // A sign-in belongs to this computer: the importer signs in there.
                HttpAuth::None | HttpAuth::OAuth => None,
                HttpAuth::Bearer { .. } => Some(ctx.placeholders.add(
                    &key,
                    PlaceholderKind::SecretReference,
                    format!("name of the secret holding the bearer token for \"{name}\""),
                    true,
                )),
            };
            McpTransportDef::Http {
                url,
                headers,
                bearer_token,
            }
        }
    };
    McpServerDef {
        key,
        name,
        transport,
        employees: if for_company { Vec::new() } else { employees },
    }
}

fn stdio_def(ctx: &mut Ctx, key: &str, name: &str, c: &StdioConfig) -> McpTransportDef {
    let command = if looks_like_local_path(&c.command) || looks_secret(&c.command) {
        ValueDef::Fill(ctx.placeholders.add(
            key,
            PlaceholderKind::LocalPath,
            format!("program that starts MCP server \"{name}\" on this computer"),
            true,
        ))
    } else {
        ValueDef::Text(c.command.clone())
    };
    let mut args = Vec::with_capacity(c.args.len());
    let mut previous_flag_sensitive = false;
    for (i, arg) in c.args.iter().enumerate() {
        let what = format!("argument {} of MCP server \"{name}\"", i + 1);
        let def = arg_def(ctx, key, &what, arg, previous_flag_sensitive);
        previous_flag_sensitive = match arg.0.as_slice() {
            [TemplatePart::Text { text }] => {
                text.starts_with('-') && !text.contains('=') && sensitive_name(text)
            }
            _ => false,
        };
        args.push(def);
    }
    let env = c
        .env
        .iter()
        .map(|(var, value)| named_fill(ctx, key, name, "environment variable", var, value))
        .collect();
    if !c.env_passthrough.is_empty() {
        ctx.notes.push(format!(
            "MCP server \"{name}\": inherited environment variables were not exported"
        ));
    }
    let working_dir = c.working_dir.as_ref().map(|_| {
        ctx.placeholders.add(
            key,
            PlaceholderKind::LocalPath,
            format!("working folder of MCP server \"{name}\" (optional)"),
            false,
        )
    });
    McpTransportDef::Stdio {
        command,
        args,
        env,
        working_dir,
    }
}

fn arg_def(
    ctx: &mut Ctx,
    key: &str,
    what: &str,
    arg: &SecretTemplate,
    after_sensitive_flag: bool,
) -> ValueDef {
    let secret = |ctx: &mut Ctx| {
        ctx.placeholders.add(
            key,
            PlaceholderKind::SecretReference,
            format!("{what}: name of the secret to pass"),
            true,
        )
    };
    match arg.0.as_slice() {
        [TemplatePart::Text { text }] => {
            let positional = !text.starts_with('-');
            let flag_value = text
                .split_once('=')
                .filter(|(flag, _)| flag.starts_with('-'))
                .map(|(_, value)| value);
            if after_sensitive_flag
                || looks_secret(text)
                || (positional && !looks_like_local_path(text) && looks_secret_strict(text))
                || flag_value.is_some_and(looks_secret_strict)
            {
                if let Some((flag, _)) = text.split_once('=')
                    && flag.starts_with('-')
                    && !looks_secret(flag)
                {
                    let prefix = format!("{flag}=");
                    return ValueDef::Prefixed {
                        prefix,
                        fill: secret(ctx),
                    };
                }
                return ValueDef::Fill(secret(ctx));
            }
            if let Some((flag, value)) = text.split_once('=')
                && flag.starts_with('-')
                && sensitive_name(flag)
                && !value.is_empty()
            {
                return ValueDef::Prefixed {
                    prefix: format!("{flag}="),
                    fill: secret(ctx),
                };
            }
            if text.split('=').any(looks_like_local_path) {
                return ValueDef::Fill(ctx.placeholders.add(
                    key,
                    PlaceholderKind::LocalPath,
                    format!("{what}: a folder or file on this computer"),
                    true,
                ));
            }
            ValueDef::Text(text.clone())
        }
        [TemplatePart::Text { text }, TemplatePart::Secret { .. }]
            if !looks_secret(text) && !looks_like_local_path(text) =>
        {
            ValueDef::Prefixed {
                prefix: text.clone(),
                fill: secret(ctx),
            }
        }
        [] => ValueDef::Text(String::new()),
        _ => ValueDef::Fill(secret(ctx)),
    }
}

fn named_fill(
    ctx: &mut Ctx,
    key: &str,
    server: &str,
    what: &str,
    name: &str,
    value: &SecretTemplate,
) -> NamedFill {
    let secret = !value.is_plain() || sensitive_name(name);
    let (kind, description) = if secret {
        (
            PlaceholderKind::SecretReference,
            format!("{what} {name} of MCP server \"{server}\": name of the secret to use"),
        )
    } else {
        (
            PlaceholderKind::Value,
            format!("{what} {name} of MCP server \"{server}\": its value"),
        )
    };
    NamedFill {
        name: name.to_string(),
        fill: ctx.placeholders.add(key, kind, description, true),
    }
}

/// A URL may travel as text when it carries no user info, query, fragment
/// or secret-looking part (host or path segment, checked strictly) and does
/// not point at a local file.
fn url_is_shareable(url: &str) -> bool {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = after_scheme.split('/').next().unwrap_or_default();
    !authority.contains('@')
        && !url.contains('?')
        && !url.contains('#')
        && !looks_secret(url)
        && !looks_like_local_path(url)
        && !after_scheme
            .split(['/', '.', '-', '_'])
            .any(looks_secret_strict)
}

#[cfg(test)]
mod tests {
    use super::url_is_shareable;

    #[test]
    fn urls_with_credentials_query_or_fragment_never_travel() {
        assert!(url_is_shareable("https://example.com/mcp"));
        // The MCP service refuses these, but a stored one must still be held back.
        assert!(!url_is_shareable("https://user:pw@example.com/mcp"));
        assert!(!url_is_shareable("https://token@example.com/mcp"));
        assert!(!url_is_shareable("https://example.com/mcp?key=abc"));
        assert!(!url_is_shareable("https://example.com/mcp#key"));
    }
}
