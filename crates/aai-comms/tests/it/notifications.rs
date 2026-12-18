use crate::common::TestClock;
use aai_comms::notification::PREFERENCES_KEY;
use aai_comms::{
    CommsError, EntityRefs, KindPreference, NewNotification, NotificationFilter, NotificationId,
    NotificationKind, NotificationPreferences, NotificationService, NotifyOutcome, QuietHours,
    Severity, SuppressReason,
};
use aai_core::id::{AccountId, EmployeeId, TaskId};
use aai_core::{Event, EventBus, EventKind};
use aai_storage::Db;
use chrono::{NaiveTime, TimeZone, Utc};
use serde_json::json;

mod events;
mod preferences;
mod storage;

struct Fixture {
    db: Db,
    bus: EventBus,
    clock: TestClock,
    svc: NotificationService,
}

async fn fixture() -> Fixture {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(64);
    let clock = TestClock::new();
    let svc = NotificationService::with_clock(db.clone(), bus.clone(), clock.as_clock());
    Fixture {
        db,
        bus,
        clock,
        svc,
    }
}

fn delivered(outcome: NotifyOutcome) -> aai_comms::Delivery {
    match outcome {
        NotifyOutcome::Delivered(d) => d,
        NotifyOutcome::Suppressed(reason) => {
            panic!("expected delivery, got suppression: {reason:?}")
        }
    }
}
