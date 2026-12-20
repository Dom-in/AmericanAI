use crate::common::{Harness, emp};
use aai_comms::{NewMessage, Participant};

#[tokio::test]
async fn summaries_hold_the_last_live_message_and_unread_per_conversation() {
    let h = Harness::new().await;
    let (_, a) = emp();
    let (_, b) = emp();
    let (_, c) = emp();
    let owner = Participant::Owner;
    let with_a = h.comms.direct_channel(owner, a).await.unwrap().id;
    let with_b = h.comms.direct_channel(b, owner).await.unwrap().id;
    let with_c = h.comms.direct_channel(owner, c).await.unwrap().id;
    // A conversation the owner is not part of never shows up.
    let private = h.comms.direct_channel(a, b).await.unwrap().id;
    let post = |ch, who, text: &str| h.comms.post(NewMessage::chat(ch, who, text.to_string()));
    post(private, a, "between us").await.unwrap();
    post(with_a, a, "one").await.unwrap();
    let two = post(with_a, a, &"é".repeat(300)).await.unwrap();
    post(with_b, b, "hello").await.unwrap();
    post(with_b, owner, "hi back").await.unwrap();

    let got = h.comms.direct_summaries(owner).await.unwrap();
    assert_eq!(
        got.iter().map(|d| d.channel_id).collect::<Vec<_>>(),
        [with_b, with_a, with_c],
        "newest first, empty last"
    );
    assert_eq!((got[0].other, got[0].unread), (b, 1));
    let last = got[0].last.as_ref().unwrap();
    assert_eq!((last.author, last.preview.as_str()), (owner, "hi back"));
    assert_eq!(got[1].unread, 2);
    assert_eq!(got[1].last.as_ref().unwrap().preview, "é".repeat(200));
    assert!(got[2].last.is_none());
    assert_eq!(got[2].unread, 0);

    // Deleting the newest message shows the one before it; reading clears.
    h.comms.delete_message(two.id, owner).await.unwrap();
    h.comms.mark_read(with_b, owner, None).await.unwrap();
    let got = h.comms.direct_summaries(owner).await.unwrap();
    let of = |id| got.iter().find(|d| d.channel_id == id).unwrap();
    assert_eq!(of(with_a).last.as_ref().unwrap().preview, "one");
    assert_eq!(of(with_a).unread, 1);
    assert_eq!(of(with_b).unread, 0);
}

#[tokio::test]
async fn looking_for_a_conversation_does_not_create_it() {
    let h = Harness::new().await;
    let (_, a) = emp();
    let find = || h.comms.find_direct_channel(a, Participant::Owner);
    assert!(find().await.unwrap().is_none());
    assert!(find().await.unwrap().is_none());
    let made = h.comms.direct_channel(Participant::Owner, a).await.unwrap();
    assert_eq!(find().await.unwrap().unwrap().id, made.id);
}
