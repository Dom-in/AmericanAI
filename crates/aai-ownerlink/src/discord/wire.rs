//! The parts of Discord's payloads that are read. Unknown fields are
//! ignored; a message missing what the rules need is not a message.
//! <https://docs.discord.com/developers/events/gateway-events>

use super::parse_id;
use serde::Deserialize;
use serde_json::Value;

/// <https://docs.discord.com/developers/topics/opcodes-and-status-codes#gateway>
pub(crate) mod op {
    pub const DISPATCH: u64 = 0;
    pub const HEARTBEAT: u64 = 1;
    pub const IDENTIFY: u64 = 2;
    pub const RESUME: u64 = 6;
    pub const RECONNECT: u64 = 7;
    pub const INVALID_SESSION: u64 = 9;
    pub const HELLO: u64 = 10;
    pub const HEARTBEAT_ACK: u64 = 11;
}

#[derive(Debug, Deserialize)]
pub(crate) struct Frame {
    pub op: u64,
    #[serde(default)]
    pub d: Value,
    #[serde(default)]
    pub s: Option<i64>,
    #[serde(default)]
    pub t: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Hello {
    pub heartbeat_interval: u64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Ready {
    pub session_id: String,
    pub resume_gateway_url: String,
    pub user: User,
}

#[derive(Debug, Deserialize)]
pub(crate) struct User {
    pub id: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub bot: bool,
    #[serde(default)]
    pub system: bool,
}

/// `DEFAULT` and `REPLY`: what a person types. Everything else is a notice.
const TYPED: [u64; 2] = [0, 19];

#[derive(Debug, Deserialize)]
struct RawMessage {
    id: String,
    channel_id: String,
    #[serde(default)]
    guild_id: Option<String>,
    author: User,
    #[serde(rename = "type")]
    kind: u64,
    #[serde(default)]
    webhook_id: Option<Value>,
    #[serde(default)]
    application_id: Option<Value>,
    #[serde(default)]
    content: String,
}

/// A message typed by a person, as Discord reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Typed {
    pub id: i64,
    pub channel_id: String,
    /// `None` in a direct message.
    pub guild_id: Option<String>,
    pub author_id: String,
    pub content: String,
}

/// `None` for bots, webhooks, apps, system messages and anything malformed.
pub(crate) fn typed(d: Value) -> Option<Typed> {
    let m: RawMessage = serde_json::from_value(d).ok()?;
    let a = &m.author;
    if a.bot || a.system || m.webhook_id.is_some() || m.application_id.is_some() {
        return None;
    }
    if !TYPED.contains(&m.kind) {
        return None;
    }
    parse_id(&m.channel_id)?;
    parse_id(&a.id)?;
    if let Some(g) = &m.guild_id {
        parse_id(g)?;
    }
    Some(Typed {
        id: parse_id(&m.id)?,
        channel_id: m.channel_id,
        guild_id: m.guild_id,
        author_id: m.author.id,
        content: m.content,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_person_types() {
        let base = json!({
            "id": "1300000000000000001", "channel_id": "1300000000000000002",
            "author": {"id": "1300000000000000003", "username": "dom"},
            "type": 0, "content": "status",
        });
        assert!(typed(base.clone()).is_some());
        for (key, value) in [
            ("webhook_id", json!("1300000000000000009")),
            ("application_id", json!("1300000000000000009")),
            ("type", json!(20)),
            ("type", json!(7)),
            ("author", json!({"id": "1300000000000000003", "bot": true})),
            (
                "author",
                json!({"id": "1300000000000000003", "system": true}),
            ),
            ("author", json!({"id": "dom"})),
            ("author", json!(null)),
            ("id", json!("../x")),
            ("id", json!(5)),
            ("guild_id", json!("")),
            ("channel_id", json!("1/messages")),
        ] {
            let mut m = base.clone();
            m[key] = value.clone();
            assert_eq!(typed(m), None, "{key} {value}");
        }
    }
}
