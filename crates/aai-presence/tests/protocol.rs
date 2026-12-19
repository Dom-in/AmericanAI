use aai_presence::protocol::{
    self, Incoming, MAX_FRAME_LEN, Opcode, classify, encode_frame, read_frame,
};
use aai_presence::{
    DetailLevel, PresenceSettings, PresenceState, SETTINGS_KEY, build_activity, load_settings,
    save_settings,
};
use serde_json::json;

#[test]
fn frames_are_little_endian_op_and_length_then_json() {
    let bytes = encode_frame(
        Opcode::Handshake,
        &protocol::handshake("1577250438200434739"),
    );
    assert_eq!(&bytes[0..4], &[0, 0, 0, 0]);
    let len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    assert_eq!(len, bytes.len() - 8);
    let body: serde_json::Value = serde_json::from_slice(&bytes[8..]).unwrap();
    assert_eq!(body, json!({"v": 1, "client_id": "1577250438200434739"}));

    let close = encode_frame(Opcode::Close, &json!({}));
    assert_eq!(&close[0..4], &[2, 0, 0, 0]);
}

#[tokio::test]
async fn read_frame_round_trips_and_refuses_oversized_frames() {
    let mut bytes = encode_frame(Opcode::Ping, &json!({"a": 1}));
    bytes.extend(encode_frame(Opcode::Frame, &json!({"cmd": "X"})));
    let mut r = bytes.as_slice();
    assert_eq!(read_frame(&mut r).await.unwrap(), (3, json!({"a": 1})));
    assert_eq!(read_frame(&mut r).await.unwrap(), (1, json!({"cmd": "X"})));
    assert!(read_frame(&mut r).await.is_err(), "end of stream");

    let mut huge = Vec::new();
    huge.extend(1u32.to_le_bytes());
    huge.extend((MAX_FRAME_LEN + 1).to_le_bytes());
    assert!(read_frame(&mut huge.as_slice()).await.is_err());

    let mut junk = Vec::new();
    junk.extend(1u32.to_le_bytes());
    junk.extend(3u32.to_le_bytes());
    junk.extend(b"{{{");
    assert!(read_frame(&mut junk.as_slice()).await.is_err());
}

#[test]
fn set_activity_carries_pid_activity_and_nonce_and_clear_has_no_activity() {
    let activity = build_activity(&PresenceState::default(), &PresenceSettings::default());
    let set = protocol::set_activity(7, activity.as_ref(), "n-1");
    assert_eq!(set["cmd"], "SET_ACTIVITY");
    assert_eq!(set["nonce"], "n-1");
    assert_eq!(set["args"]["pid"], 7);
    assert_eq!(set["args"]["activity"]["type"], 0);

    let clear = protocol::set_activity(7, None, "n-2");
    assert_eq!(clear["args"], json!({"pid": 7}));
}

#[test]
fn incoming_frames_are_classified() {
    assert_eq!(
        classify(&json!({"cmd": "DISPATCH", "evt": "READY", "data": {}})),
        Incoming::Ready
    );
    assert_eq!(
        classify(
            &json!({"cmd": "SET_ACTIVITY", "evt": "ERROR", "nonce": "n", "data": {"code": 4000, "message": "m"}})
        ),
        Incoming::Error {
            nonce: Some("n".into()),
            code: 4000,
            message: "m".into()
        }
    );
    assert_eq!(
        classify(&json!({"cmd": "SET_ACTIVITY", "data": null, "nonce": "n"})),
        Incoming::Reply { nonce: "n".into() }
    );
    assert_eq!(classify(&json!({"cmd": "DISPATCH"})), Incoming::Other);
}

#[tokio::test]
async fn settings_default_persist_and_report_corruption() {
    let db = aai_storage::Db::open_in_memory().await.unwrap();
    let defaults = load_settings(&db).await.unwrap();
    assert_eq!(defaults, PresenceSettings::default());
    assert!(defaults.enabled && defaults.show_elapsed_time && defaults.show_button);
    assert_eq!(defaults.detail, DetailLevel::Basic);

    let chosen = PresenceSettings {
        enabled: false,
        detail: DetailLevel::Detailed,
        show_elapsed_time: false,
        show_button: false,
    };
    save_settings(&db, &chosen).await.unwrap();
    assert_eq!(load_settings(&db).await.unwrap(), chosen);

    // Older stored values without newer fields keep the defaults for those.
    db.settings()
        .set(SETTINGS_KEY, &json!({"enabled": false}))
        .await
        .unwrap();
    let partial = load_settings(&db).await.unwrap();
    assert!(!partial.enabled && partial.show_button);

    // A value that does not parse is an error, not a silent reset.
    db.settings()
        .set(SETTINGS_KEY, &json!({"detail": "everything"}))
        .await
        .unwrap();
    assert!(load_settings(&db).await.is_err());
}
