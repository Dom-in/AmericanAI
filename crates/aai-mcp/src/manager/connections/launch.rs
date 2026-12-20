//! Launch checks and opening a transport for a server.

use super::*;
use crate::oauth::ServerTokens;

impl Inner {
    pub(crate) fn slot(&self, id: McpServerId) -> Arc<Slot> {
        self.slots
            .lock()
            .entry(id)
            .or_insert_with(|| Arc::new(Slot::new(self.config.tool_list_ttl)))
            .clone()
    }

    pub(crate) fn reset_backoff(&self, id: McpServerId) {
        if let Some(slot) = self.slots.lock().get(&id) {
            slot.mark_healthy();
        }
    }

    pub(crate) async fn launch_status(&self, server: &McpServer) -> McpResult<LaunchStatus> {
        let McpTransport::Stdio(config) = &server.transport else {
            return Ok(LaunchStatus {
                required: false,
                approved: true,
                spec_hash: None,
                command: None,
                working_dir: None,
                env_names: Vec::new(),
                approved_by: None,
                approved_at: None,
            });
        };
        let hash = config.launch_spec_hash()?;
        let approval = self
            .store
            .launch_approval(server.id)
            .await?
            .filter(|a| a.spec_hash == hash);
        let mut env_names: Vec<String> = config
            .env
            .keys()
            .chain(config.env_passthrough.iter())
            .cloned()
            .collect();
        env_names.sort();
        env_names.dedup();
        Ok(LaunchStatus {
            required: true,
            approved: approval.is_some(),
            spec_hash: Some(hash),
            command: Some(config.display_command()),
            working_dir: config.working_dir.as_ref().map(|p| p.display().to_string()),
            env_names,
            approved_by: approval.as_ref().map(|a| a.approved_by.clone()),
            approved_at: approval.map(|a| a.approved_at),
        })
    }

    /// Build the transport for a server, resolving secrets at this moment only.
    pub(super) fn open_transport(
        &self,
        server: &McpServer,
    ) -> McpResult<(Arc<dyn Transport>, bool)> {
        match &server.transport {
            McpTransport::Stdio(config) => {
                let mut configured = BTreeMap::new();
                for (name, template) in &config.env {
                    configured.insert(name.clone(), template.resolve(&*self.secrets)?);
                }
                let env = build_env(
                    parent_env(),
                    config.env_inherit,
                    &config.env_passthrough,
                    &configured,
                );
                let args = config
                    .args
                    .iter()
                    .map(|a| a.resolve(&*self.secrets))
                    .collect::<McpResult<Vec<_>>>()?;
                if let Some(cwd) = &config.working_dir
                    && !cwd.is_dir()
                {
                    return Err(McpError::Spawn(format!(
                        "working directory {} does not exist",
                        cwd.display()
                    )));
                }
                let program =
                    resolve_program(&config.command, &env, config.working_dir.as_deref())?;
                let spec = ProcessSpec {
                    program,
                    args,
                    cwd: config.working_dir.clone(),
                    env,
                };
                Ok((
                    Arc::new(StdioTransport::start(&spec, self.config.transport_limits)?),
                    false,
                ))
            }
            McpTransport::Http(config) => {
                let mut headers = Vec::new();
                for (name, template) in &config.headers {
                    headers.push((name.clone(), template.resolve(&*self.secrets)?));
                }
                if let HttpAuth::Bearer { token } = &config.auth {
                    let value = self
                        .secrets
                        .lookup(token)
                        .map_err(McpError::Secret)?
                        .ok_or_else(|| McpError::SecretMissing(token.to_string()))?;
                    headers.push(("Authorization".to_string(), format!("Bearer {value}")));
                }
                let transport = HttpTransport::new(
                    &config.url,
                    headers,
                    self.config.transport_limits,
                    self.config.connect_timeout,
                )?;
                let transport = if config.auth == HttpAuth::OAuth {
                    let sign_ins = self.sign_ins.get().ok_or(McpError::SignInNeeded)?;
                    transport.with_bearer_source(Arc::new(ServerTokens {
                        sign_ins: sign_ins.clone(),
                        id: server.id,
                        server_url: config.url.clone(),
                    }))
                } else {
                    transport
                };
                Ok((Arc::new(transport), true))
            }
        }
    }
}
