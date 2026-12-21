//! Workflow CRUD, versions, templates and imports.

use super::*;

impl AutomationService {
    /// Save a new workflow (version 1). A webhook trigger with an empty token
    /// gets a freshly generated one.
    pub async fn create(&self, mut spec: WorkflowSpec) -> AutomationResult<Workflow> {
        if let Trigger::Webhook { token, .. } = &mut spec.trigger
            && token.is_empty()
        {
            *token = Self::fresh_token()?;
        }
        self.check_for_save(&spec, None).await?;
        let now = self.now();
        let wf = Workflow {
            id: WorkflowId::new(),
            version: 1,
            created_at: now,
            updated_at: now,
            spec,
        };
        self.store().insert_workflow(&wf).await?;
        self.reschedule(&wf).await?;
        self.inner.wake.notify_one();
        Ok(wf)
    }

    /// Replace a workflow's definition. Any change creates a new version; the
    /// old one is kept, and runs already triggered continue on the version
    /// they started with. Saving an identical definition changes nothing, and
    /// a change to `enabled` alone is applied without a new version.
    pub async fn update(&self, id: WorkflowId, spec: WorkflowSpec) -> AutomationResult<Workflow> {
        let current = self.get(id).await?;
        self.update_from(current, spec).await
    }

    /// [`Self::update`] for an edit of `current`, the workflow as the caller
    /// read it. Refused as a conflict when it was changed or switched on or
    /// off since, so the edit cannot undo that.
    pub async fn update_from(
        &self,
        current: Workflow,
        spec: WorkflowSpec,
    ) -> AutomationResult<Workflow> {
        self.save_edit(current, spec, None).await
    }

    /// `baseline`: with `Some`, what the pre-check starts from, saved together
    /// with the definition.
    pub(super) async fn save_edit(
        &self,
        current: Workflow,
        mut spec: WorkflowSpec,
        baseline: Option<Option<serde_json::Value>>,
    ) -> AutomationResult<Workflow> {
        let id = current.id;
        if let Trigger::Webhook { token, .. } = &mut spec.trigger
            && token.is_empty()
        {
            *token = match &current.spec.trigger {
                Trigger::Webhook {
                    token: existing, ..
                } => existing.clone(),
                _ => Self::fresh_token()?,
            };
        }
        let mut comparable = spec.clone();
        comparable.enabled = current.spec.enabled;
        if comparable == current.spec {
            return if spec.enabled == current.spec.enabled {
                Ok(current)
            } else {
                self.set_enabled(id, spec.enabled).await
            };
        }
        self.check_for_save(&spec, Some(id)).await?;
        let schedule_changed =
            spec.trigger != current.spec.trigger || spec.enabled != current.spec.enabled;
        let wf = Workflow {
            id,
            version: current.version + 1,
            created_at: current.created_at,
            updated_at: self.now(),
            spec,
        };
        self.store()
            .update_workflow(&current, &wf, baseline.as_ref().map(Option::as_ref))
            .await?;
        if schedule_changed || self.store().get_schedule(id).await?.is_none() {
            self.reschedule(&wf).await?;
        }
        self.inner.wake.notify_one();
        Ok(wf)
    }

    /// Enable or disable. Enabling re-validates against the current catalog
    /// and restarts the schedule from now (time spent disabled is not "missed").
    pub async fn set_enabled(&self, id: WorkflowId, enabled: bool) -> AutomationResult<Workflow> {
        let mut wf = self.get(id).await?;
        if wf.spec.enabled == enabled {
            return Ok(wf);
        }
        if enabled {
            let mut candidate = wf.spec.clone();
            candidate.enabled = true;
            self.check_for_save(&candidate, Some(id)).await?;
        }
        let now = self.now();
        if !self.store().set_enabled(id, enabled, now).await? {
            return Err(AutomationError::not_found("workflow", id));
        }
        wf.spec.enabled = enabled;
        wf.updated_at = now;
        if enabled {
            self.inner.after.restart(id, now).await?;
        }
        self.reschedule(&wf).await?;
        self.inner.wake.notify_one();
        Ok(wf)
    }

    pub async fn enable(&self, id: WorkflowId) -> AutomationResult<Workflow> {
        self.set_enabled(id, true).await
    }

    pub async fn disable(&self, id: WorkflowId) -> AutomationResult<Workflow> {
        self.set_enabled(id, false).await
    }

    /// Delete a workflow. Its unfinished runs are cancelled; finished runs and
    /// all versions stay readable as history.
    pub async fn delete(&self, id: WorkflowId) -> AutomationResult<()> {
        if !self.store().soft_delete(id, self.now()).await? {
            return Err(AutomationError::not_found("workflow", id));
        }
        for run in self.store().unfinished_runs_of(id).await? {
            self.cancel_run(run, "workflow deleted").await?;
        }
        Ok(())
    }

    /// Copy a workflow. The copy starts disabled, with its own webhook token.
    pub async fn duplicate(
        &self,
        id: WorkflowId,
        name: Option<String>,
    ) -> AutomationResult<Workflow> {
        let source = self.get(id).await?;
        let mut spec = source.spec;
        spec.name = name.unwrap_or_else(|| format!("{} (copy)", spec.name));
        spec.enabled = false;
        if let Trigger::Webhook { token, .. } = &mut spec.trigger {
            token.clear();
        }
        self.create(spec).await
    }

    pub async fn get(&self, id: WorkflowId) -> AutomationResult<Workflow> {
        self.store()
            .get_workflow(id)
            .await?
            .ok_or_else(|| AutomationError::not_found("workflow", id))
    }

    pub async fn list(&self, filter: &WorkflowFilter) -> AutomationResult<Vec<Workflow>> {
        self.store().list_workflows(filter).await
    }

    /// Every stored version of a workflow, oldest first (also for deleted workflows).
    pub async fn versions(&self, id: WorkflowId) -> AutomationResult<Vec<Workflow>> {
        let versions = self.store().list_versions(id).await?;
        if versions.is_empty() {
            Err(AutomationError::not_found("workflow", id))
        } else {
            Ok(versions)
        }
    }

    /// One stored version: the definition a run with this version executed.
    pub async fn get_version(&self, id: WorkflowId, version: u32) -> AutomationResult<Workflow> {
        self.store().get_version(id, version).await?.ok_or_else(|| {
            AutomationError::not_found("workflow version", format!("{id} v{version}"))
        })
    }

    /// Create a workflow from a built-in template (see [`crate::templates`]).
    /// The result is disabled so it can be reviewed first. Fails with the full
    /// list of problems when the catalog lacks an action the template uses.
    pub async fn create_from_template(
        &self,
        key: &str,
        company: Option<aai_core::id::CompanyId>,
    ) -> AutomationResult<Workflow> {
        let template = crate::templates::get(key)
            .ok_or_else(|| AutomationError::not_found("workflow template", key))?;
        let mut spec = template.spec;
        spec.company = company;
        spec.enabled = false;
        self.create(spec).await
    }

    /// Save a definition that came from elsewhere (a shared or marketplace
    /// template, an export of another installation). It always starts
    /// paused, whatever it says, and a webhook trigger gets a fresh token:
    /// the imported one is somebody else's secret URL.
    pub async fn import(&self, mut spec: WorkflowSpec) -> AutomationResult<Workflow> {
        spec.enabled = false;
        if let Trigger::Webhook { token, .. } = &mut spec.trigger {
            token.clear();
        }
        self.create(spec).await
    }
}
