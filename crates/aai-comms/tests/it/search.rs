use crate::common::{Harness, emp};
use aai_comms::{
    Blocker, CommsConfig, GuardConfig, MessageKind, MessagePayload, NewMessage, Participant,
    SearchBackend, SearchQuery,
};
use aai_core::id::{MessageId, TaskId};

mod full_text;
mod hostile;

async fn ids(h: &Harness, reader: Participant, q: SearchQuery) -> Vec<MessageId> {
    h.comms
        .search(reader, &q)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect()
}
