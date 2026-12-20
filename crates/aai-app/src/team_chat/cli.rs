//! Answers from employees who work through an external agent program.

use super::store::{Delivery, Pending};
use crate::AppCore;
use aai_core::CoreResult;
use aai_org::Employee;

impl AppCore {
    /// Not connected yet: the messages are held and say so.
    pub(super) async fn start_cli_reply(
        &self,
        e: &Employee,
        waiting: Vec<Pending>,
    ) -> CoreResult<()> {
        let why = format!(
            "{} works through an external agent program, and answering in the chat through it is not built yet",
            e.name
        );
        self.chat_store()
            .put_back(&waiting, Delivery::Held, Some(&why))
            .await
    }
}
