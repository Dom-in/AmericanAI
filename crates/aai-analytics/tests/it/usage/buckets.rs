//! Time buckets: UTC offsets, empty days, and SQL against Rust bucketing.

use super::*;

#[tokio::test]
async fn day_buckets_follow_the_utc_offset_and_include_empty_days() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", None).await;
    // 20:00 UTC on the 9th is the 10th at +05:30 and still the 9th at -08:00.
    w.usage(UsageSeed::ok(acc, "2026-03-09T20:00:00Z", 1.0))
        .await;
    // 03:00 UTC on the 12th is the 12th at +05:30 and the 11th at -08:00.
    w.usage(UsageSeed::ok(acc, "2026-03-12T03:00:00Z", 2.0))
        .await;

    for (minutes, expected) in [
        (
            330,
            [
                ("2026-03-09", None),
                ("2026-03-10", Some(1.0)),
                ("2026-03-11", None),
                ("2026-03-12", Some(2.0)),
            ],
        ),
        (
            0,
            [
                ("2026-03-09", Some(1.0)),
                ("2026-03-10", None),
                ("2026-03-11", None),
                ("2026-03-12", Some(2.0)),
            ],
        ),
        (
            -480,
            [
                ("2026-03-09", Some(1.0)),
                ("2026-03-10", None),
                ("2026-03-11", Some(2.0)),
                ("2026-03-12", None),
            ],
        ),
    ] {
        let offset = UtcOffset::from_minutes(minutes).unwrap();
        // Local days 9..=12 at this offset.
        let start = offset.to_utc(at("2026-03-09T00:00:00Z").naive_utc());
        let end = offset.to_utc(at("2026-03-13T00:00:00Z").naive_utc());
        let r = TimeRange::new(start, end, offset).unwrap();
        let series = w
            .svc
            .usage_series(&Filter::default(), &r, Bucket::Day)
            .await
            .unwrap();
        let got: Vec<(&str, Option<f64>)> = series
            .iter()
            .map(|p| (p.bucket.key.as_str(), p.figures.cost_usd.value))
            .collect();
        assert_eq!(got, expected, "offset {minutes}");
        // An empty day is present, with a real count of zero and no invented cost.
        let empty = series
            .iter()
            .find(|p| p.figures.requests.value == Some(0))
            .unwrap();
        assert_eq!(empty.figures.cost_usd.value, None);
    }
}

#[tokio::test]
async fn hour_week_and_month_buckets_match_between_sql_and_rust() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", None).await;
    let stamps = [
        "2026-01-31T23:30:00Z", // February at +05:30, January at UTC
        "2026-02-01T00:10:00Z",
        "2026-02-28T22:00:00Z", // March at +05:30
        "2026-03-01T07:59:59Z", // still February at -08:00
        "2026-03-15T22:00:00Z", // Sunday; Monday at +05:30
        "2026-03-16T00:00:00Z",
        "2026-12-31T23:59:59Z",
    ];
    for s in stamps {
        w.usage(UsageSeed::ok(acc, s, 1.0)).await;
    }
    for minutes in [0, 330, -480, 765, -210] {
        let offset = UtcOffset::from_minutes(minutes).unwrap();
        let r = TimeRange::new(
            at("2026-01-01T00:00:00Z"),
            at("2027-01-02T00:00:00Z"),
            offset,
        )
        .unwrap();
        for bucket in [Bucket::Day, Bucket::Week, Bucket::Month] {
            let series = w
                .svc
                .usage_series(&Filter::default(), &r, bucket)
                .await
                .unwrap();
            // Every request lands in exactly the bucket whose span contains it.
            let total: u64 = series
                .iter()
                .map(|p| p.figures.requests.value.unwrap())
                .sum();
            assert_eq!(total, stamps.len() as u64, "{bucket:?} at {minutes}");
            for p in &series {
                let inside = stamps
                    .iter()
                    .filter(|s| at(s) >= p.bucket.start && at(s) < p.bucket.end)
                    .count() as u64;
                assert_eq!(
                    p.figures.requests.value,
                    Some(inside),
                    "{bucket:?} {} at {minutes}",
                    p.bucket.key
                );
            }
        }
    }
    // Month boundary in detail: at +05:30, 2026-02-28T22:00Z belongs to March.
    let offset = UtcOffset::from_minutes(330).unwrap();
    let r = TimeRange::new(
        at("2026-02-01T00:00:00Z"),
        at("2026-03-20T00:00:00Z"),
        offset,
    )
    .unwrap();
    let months = w
        .svc
        .usage_series(&Filter::default(), &r, Bucket::Month)
        .await
        .unwrap();
    let keys: Vec<(&str, u64)> = months
        .iter()
        .map(|p| (p.bucket.key.as_str(), p.figures.requests.value.unwrap()))
        .collect();
    assert_eq!(keys, [("2026-02", 1), ("2026-03", 4)]);

    // Hours with a half-hour offset.
    let r = TimeRange::new(
        at("2026-03-15T21:30:00Z"),
        at("2026-03-16T00:30:00Z"),
        offset,
    )
    .unwrap();
    let hours = w
        .svc
        .usage_series(&Filter::default(), &r, Bucket::Hour)
        .await
        .unwrap();
    let keys: Vec<(&str, u64)> = hours
        .iter()
        .map(|p| (p.bucket.key.as_str(), p.figures.requests.value.unwrap()))
        .collect();
    assert_eq!(
        keys,
        [
            ("2026-03-16T03", 1),
            ("2026-03-16T04", 0),
            ("2026-03-16T05", 1)
        ]
    );
}
