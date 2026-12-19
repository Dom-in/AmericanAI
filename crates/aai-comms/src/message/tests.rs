use super::*;

#[test]
fn kind_names_match_serde() {
    for k in MessageKind::ALL {
        assert_eq!(
            serde_json::to_value(k).unwrap(),
            serde_json::Value::String(k.as_str().into())
        );
        assert_eq!(MessageKind::parse(k.as_str()), Some(k));
    }
    assert_eq!(MessageKind::parse("nope"), None);
}

#[test]
fn chat_payload_stores_null_and_rebuilds() {
    assert_eq!(
        MessagePayload::Chat.data().unwrap(),
        serde_json::Value::Null
    );
    assert_eq!(
        MessagePayload::from_parts(MessageKind::Chat, serde_json::Value::Null).unwrap(),
        MessagePayload::Chat
    );
}

#[test]
fn mismatched_payload_data_is_an_error() {
    let r = MessagePayload::from_parts(
        MessageKind::ReviewResult,
        serde_json::json!({"nonsense": true}),
    );
    assert!(r.is_err());
    assert!(MessagePayload::from_parts(MessageKind::Escalation, serde_json::Value::Null).is_err());
}
