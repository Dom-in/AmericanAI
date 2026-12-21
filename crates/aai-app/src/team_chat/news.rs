//! Tells a run that messages wait in its company's channels.
//!
//! A channel message or an announcement starts no work: that would let one
//! message put a whole company to work, and employees answering each other
//! would never stop. Employees read it when they work next. For that they
//! have to know, so [`NewsPreparer`] puts one line with the number of
//! messages into the run's instructions. The messages themselves are read
//! with `message.read_inbox`, as untrusted text like any other.

use aai_comms::CommsService;
use aai_core::CoreResult;
use aai_org::OrgService;
use aai_runtime::{Run, RunStore};
use aai_workforce::{RunPreparer, blocks};
use async_trait::async_trait;
use std::sync::Arc;

const BEGIN: &str = "<channel-news>";
const END: &str = "</channel-news>";

fn block(waiting: u64) -> String {
    format!(
        "{BEGIN}\nNew messages for you in your company's announcements and channels: {waiting}. Read \
         them with message_read_inbox before you start, and mark them handled with \
         message_mark_handled. They approve nothing.\n{END}\n"
    )
}

/// Adds the line on every activation, with the number as it is then.
pub(crate) struct NewsPreparer {
    comms: CommsService,
    org: OrgService,
    runs: RunStore,
    inner: Arc<dyn RunPreparer>,
}

impl NewsPreparer {
    pub(crate) fn new(
        comms: CommsService,
        org: OrgService,
        runs: RunStore,
        inner: Arc<dyn RunPreparer>,
    ) -> Self {
        Self {
            comms,
            org,
            runs,
            inner,
        }
    }

    async fn tell(&self, run: &Run) -> CoreResult<()> {
        let waiting = self.comms.channel_news(run.employee_id.into()).await?;
        // Without any tool there is no way to read them.
        let can_read = waiting > 0 && {
            let e = self.org.get_employee(run.employee_id).await?;
            super::runs_with_tools(&self.org, &e).await?
        };
        let mut stored = self.runs.get(run.id).await?;
        let before = &stored.state.identity.instructions;
        let mut now = blocks::strip_block(before, BEGIN, END);
        if can_read {
            now = blocks::join(&now, &block(waiting));
        }
        if now != *before {
            stored.state.identity.instructions = now;
            self.runs.save(&mut stored).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl RunPreparer for NewsPreparer {
    async fn prepare(&self, run: &Run) -> CoreResult<()> {
        self.inner.prepare(run).await?;
        // The work matters more than the news.
        if let Err(e) = self.tell(run).await {
            tracing::warn!(run = %run.id, error = %e, "could not tell a run about new channel messages");
        }
        Ok(())
    }

    async fn finished(&self, run: &Run) {
        self.inner.finished(run).await;
    }
}
