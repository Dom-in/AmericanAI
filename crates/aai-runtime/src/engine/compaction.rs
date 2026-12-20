//! What a run's next request holds, and condensing its older messages when
//! the owner asks ("Compact now").
//!
//! Condensing changes only what is *sent*: the run gets a
//! [`CompactionMark`], and the [`RequestShaper`] sends the messages before
//! it as a summary from then on. The stored transcript keeps every message.
//! Nothing here calls a model.

use super::*;
use crate::shaper::CompactionOffer;
use crate::state::CompactionMark;
use aai_gateway::ChatRequest;
use std::sync::MutexGuard;

/// The request a run's next step would send, built the way the run loop
/// builds it.
#[derive(Debug, Clone)]
pub struct RunContext {
    pub run: Run,
    pub request: ChatRequest,
    /// Messages left out because they do not fit the model.
    pub omitted: usize,
    /// What condensing now would do; `None` when it would free too little.
    pub offer: Option<CompactionOffer>,
    /// The owner asked while the run was working; its next step does it.
    pub requested: bool,
}

/// When a requested compaction takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionReach {
    /// Recorded on the run: its next request is already shorter.
    Now,
    /// The run is working: done before its next model call. Held in memory
    /// until then, so closing the app first drops the request.
    NextStep,
}

impl Engine {
    /// What the run's next model request would contain. Changes nothing.
    pub async fn run_context(&self, id: RunId) -> Result<RunContext, RuntimeError> {
        let run = self.store.get(id).await?;
        let transcript = self.store.messages(id).await?;
        let view = self.shaper.transcript(&run, &transcript);
        let handover = if run.state.pending_handover {
            self.store.handovers(id).await?.pop()
        } else {
            None
        };
        let (request, omitted) = build_request(
            &run,
            &view,
            self.tool_specs(&run),
            handover.as_ref(),
            self.cfg.budget,
        );
        let request = self.shaper.request(&run, &transcript, request);
        let going = !run.status.is_terminal();
        let offer = if going {
            self.shaper.compaction_offer(&run, &transcript)
        } else {
            None
        };
        let requested = going && self.compaction_requests()?.contains(&id);
        Ok(RunContext {
            run,
            request,
            omitted,
            offer,
            requested,
        })
    }

    /// Condense the run's older messages. A working run does it at its next
    /// step boundary; otherwise it is recorded on the run at once. Refused
    /// when the run has ended or there is too little to gain.
    pub async fn compact_now(
        &self,
        id: RunId,
    ) -> Result<(CompactionOffer, CompactionReach), RuntimeError> {
        let offer = self.offer_for(&self.store.get(id).await?).await?;
        let Some(_guard) = self.hold_or_request(id)? else {
            return Ok((offer, CompactionReach::NextStep));
        };
        // Read again: the run may have moved on before it was held.
        let mut run = self.store.get(id).await?;
        let offer = self.offer_for(&run).await?;
        mark(&mut run, offer);
        self.store.save(&mut run).await?;
        Ok((offer, CompactionReach::Now))
    }

    /// Keep the run from starting while it is changed, or, when it is
    /// already working, leave the request for its next step boundary.
    fn hold_or_request(&self, id: RunId) -> Result<Option<Guard>, RuntimeError> {
        let mut executing = self
            .executing
            .lock()
            .map_err(|_| RuntimeError::Corrupt("execution guard poisoned".into()))?;
        if executing.insert(id) {
            return Ok(Some(Guard {
                set: self.executing.clone(),
                id,
            }));
        }
        self.compaction_requests()?.insert(id);
        Ok(None)
    }

    async fn offer_for(&self, run: &Run) -> Result<CompactionOffer, RuntimeError> {
        if run.status.is_terminal() {
            return Err(RuntimeError::CannotCompact("the run has ended".into()));
        }
        let transcript = self.store.messages(run.id).await?;
        self.shaper
            .compaction_offer(run, &transcript)
            .ok_or_else(|| {
                RuntimeError::CannotCompact(
                    "the older messages are too short for this to free anything useful".into(),
                )
            })
    }

    /// At the step boundary: carry out a waiting request. One that no longer
    /// frees anything is dropped.
    pub(super) async fn settle_compaction_request(
        &self,
        run: &mut Run,
        transcript: &[Message],
    ) -> Result<(), RuntimeError> {
        if !self.compaction_requests()?.remove(&run.id) {
            return Ok(());
        }
        if let Some(offer) = self.shaper.compaction_offer(run, transcript) {
            mark(run, offer);
            self.store.save(run).await?;
        }
        Ok(())
    }

    /// An ended run takes no more requests.
    pub(super) fn drop_compaction_request(&self, id: RunId) -> Result<(), RuntimeError> {
        self.compaction_requests()?.remove(&id);
        Ok(())
    }

    fn compaction_requests(&self) -> Result<MutexGuard<'_, HashSet<RunId>>, RuntimeError> {
        self.compacting
            .lock()
            .map_err(|_| RuntimeError::Corrupt("compaction requests poisoned".into()))
    }
}

fn mark(run: &mut Run, offer: CompactionOffer) {
    run.state.compaction = Some(CompactionMark {
        messages: offer.messages,
        at: aai_core::now(),
    });
}
