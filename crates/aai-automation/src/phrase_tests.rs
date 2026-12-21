use super::*;
use Weekday::{Fri, Mon, Sat, Sun, Thu, Tue, Wed};

fn daily(t: &str) -> ScheduleSpec {
    ScheduleSpec::DailyAt { time: t.into() }
}
fn weekdays(t: &str) -> ScheduleSpec {
    ScheduleSpec::Weekdays { time: t.into() }
}
fn weekly(days: &[Weekday], t: &str) -> ScheduleSpec {
    ScheduleSpec::Weekly {
        days: days.to_vec(),
        time: t.into(),
    }
}
fn cron(e: &str) -> ScheduleSpec {
    ScheduleSpec::Cron {
        expression: e.into(),
    }
}
fn hours(hours: u32) -> ScheduleSpec {
    ScheduleSpec::EveryHours { hours }
}
fn minutes(minutes: u32) -> ScheduleSpec {
    ScheduleSpec::EveryMinutes { minutes }
}

#[track_caller]
fn reads(text: &str, spec: ScheduleSpec, task: &str) {
    match parse(text) {
        Ok(p) => assert_eq!((p.spec, p.task.as_str()), (spec, task), "{text}"),
        Err(e) => panic!("{text}: {e:?}"),
    }
}

#[test]
fn english_sentences() {
    for (text, spec, task) in [
        (
            "Every Monday at 9, summarise open PRs",
            weekly(&[Mon], "09:00"),
            "Summarise open PRs",
        ),
        (
            "every monday at 9 summarise open PRs",
            weekly(&[Mon], "09:00"),
            "Summarise open PRs",
        ),
        (
            "Summarise open PRs every Monday and Thursday at 17:30.",
            weekly(&[Mon, Thu], "17:30"),
            "Summarise open PRs",
        ),
        (
            "Summarise open PRs at 9am every weekday",
            weekdays("09:00"),
            "Summarise open PRs",
        ),
        (
            "Each working day at 8.15 check the build",
            weekdays("08:15"),
            "Check the build",
        ),
        (
            "Monday to Friday at 8, check the build",
            weekdays("08:00"),
            "Check the build",
        ),
        (
            "Mon - Wed at 8, check the build",
            weekly(&[Mon, Tue, Wed], "08:00"),
            "Check the build",
        ),
        (
            "every fri-mon at 8 check the site",
            weekly(&[Fri, Sat, Sun, Mon], "08:00"),
            "Check the site",
        ),
        (
            "On Mondays, Wednesdays and Fridays at noon: post the menu",
            weekly(&[Mon, Wed, Fri], "12:00"),
            "Post the menu",
        ),
        (
            "every day at 12 am back up the notes",
            daily("00:00"),
            "Back up the notes",
        ),
        (
            "every day at 12:30 p.m. back up the notes",
            daily("12:30"),
            "Back up the notes",
        ),
        (
            "every evening at 7 write a recap",
            daily("19:00"),
            "Write a recap",
        ),
        (
            "every day at 7 in the evening write a recap",
            daily("19:00"),
            "Write a recap",
        ),
        (
            "every night at 2 check the backups",
            daily("02:00"),
            "Check the backups",
        ),
        (
            "every weekend at 10 water the plants",
            weekly(&[Sat, Sun], "10:00"),
            "Water the plants",
        ),
        ("every 2 hours check the inbox", hours(2), "Check the inbox"),
        (
            "check the inbox every fifteen minutes",
            minutes(15),
            "Check the inbox",
        ),
        ("every hour, check the inbox", hours(1), "Check the inbox"),
        (
            "On the 1st of every month at 10, send the invoice summary",
            cron("0 10 1 * *"),
            "Send the invoice summary",
        ),
        (
            "every month on the 15th at 9:05 send the invoice summary",
            cron("5 9 15 * *"),
            "Send the invoice summary",
        ),
        (
            "every week on Friday at 16 write the week's report",
            weekly(&[Fri], "16:00"),
            "Write the week's report",
        ),
    ] {
        reads(text, spec, task);
        assert_eq!(parse(text).unwrap().language, PhraseLanguage::English);
    }
}

#[test]
fn polish_sentences() {
    for (text, spec, task) in [
        (
            "W każdy poniedziałek o 9 podsumuj otwarte PR-y",
            weekly(&[Mon], "09:00"),
            "Podsumuj otwarte PR-y",
        ),
        (
            "w kazdy poniedzialek o 9 podsumuj otwarte PR-y",
            weekly(&[Mon], "09:00"),
            "Podsumuj otwarte PR-y",
        ),
        (
            "Co poniedziałek o dziewiątej, podsumuj otwarte PR-y",
            weekly(&[Mon], "09:00"),
            "Podsumuj otwarte PR-y",
        ),
        (
            "Podsumuj otwarte PR-y we wtorki i czwartki o 17:30",
            weekly(&[Tue, Thu], "17:30"),
            "Podsumuj otwarte PR-y",
        ),
        (
            "codziennie o 8 rano sprawdź skrzynkę",
            daily("08:00"),
            "Sprawdź skrzynkę",
        ),
        (
            "codziennie o 7 wieczorem napisz podsumowanie",
            daily("19:00"),
            "Napisz podsumowanie",
        ),
        (
            "O 7 wieczorem w każdy piątek napisz podsumowanie",
            weekly(&[Fri], "19:00"),
            "Napisz podsumowanie",
        ),
        (
            "W dni robocze o 8.15 sprawdź build",
            weekdays("08:15"),
            "Sprawdź build",
        ),
        (
            "od poniedziałku do piątku o godz. 8 sprawdź build",
            weekdays("08:00"),
            "Sprawdź build",
        ),
        (
            "co tydzień w środę o 12 wyślij menu",
            weekly(&[Wed], "12:00"),
            "Wyślij menu",
        ),
        (
            "w weekendy w południe podlej kwiaty",
            weekly(&[Sat, Sun], "12:00"),
            "Podlej kwiaty",
        ),
        (
            "co 2 godziny sprawdzaj skrzynkę",
            hours(2),
            "Sprawdzaj skrzynkę",
        ),
        (
            "sprawdzaj skrzynkę co piętnaście minut",
            minutes(15),
            "Sprawdzaj skrzynkę",
        ),
        (
            "co godzinę sprawdzaj skrzynkę",
            hours(1),
            "Sprawdzaj skrzynkę",
        ),
        (
            "Pierwszego dnia każdego miesiąca o 10 wyślij zestawienie faktur",
            cron("0 10 1 * *"),
            "Wyślij zestawienie faktur",
        ),
        (
            "15. dnia miesiąca o 9:05 wyślij zestawienie faktur",
            cron("5 9 15 * *"),
            "Wyślij zestawienie faktur",
        ),
    ] {
        reads(text, spec, task);
        assert_eq!(parse(text).unwrap().language, PhraseLanguage::Polish);
    }
}

/// The time may stand elsewhere, but a number that counts things is no time.
#[test]
fn a_time_away_from_the_day_is_found_or_asked_for() {
    reads(
        "Every Monday summarise open PRs at 9",
        weekly(&[Mon], "09:00"),
        "Summarise open PRs",
    );
    reads(
        "Co poniedziałek podsumuj PR-y o 7 wieczorem",
        weekly(&[Mon], "19:00"),
        "Podsumuj PR-y",
    );
    for text in [
        "Every Monday look at 3 sites",
        "Co poniedziałek napisz raport o 3 błędach",
        "every morning write a recap",
        "codziennie rano napisz podsumowanie",
    ] {
        assert_eq!(parse(text), Err(PhraseProblem::MissingTime), "{text}");
    }
}

/// "daily" in "a daily report" does not compete with the real schedule.
#[test]
fn adjectives_are_not_schedules_next_to_one() {
    reads(
        "Every Friday at 16 collect the daily notes",
        weekly(&[Fri], "16:00"),
        "Collect the daily notes",
    );
    reads(
        "Send a recap daily at 18:00",
        daily("18:00"),
        "Send a recap",
    );
    reads(
        "every Monday at 9 prepare the meeting at 10:30",
        weekly(&[Mon], "09:00"),
        "Prepare the meeting at 10:30",
    );
}

/// Anything that cannot be kept exactly is refused, never simplified.
#[test]
fn what_cannot_be_kept_is_refused() {
    use PhraseProblem as P;
    let kind = |text: &str| match parse(text) {
        Ok(p) => panic!("{text}: read as {p:?}"),
        Err(e) => e,
    };
    for text in [
        "every other Monday at 9 write a report",
        "every second week on Monday at 9 write a report",
        "every 2 weeks write a report",
        "every 3 days at 9 write a report",
        "every Monday at 9 until June write a report",
        "every day at 9 except Sunday write a report",
        "every day at 9, except on Sunday, write a report",
        "every hour from 9 to 17 check the inbox",
        "every 2 hours on weekdays check the inbox",
        "every hour in the morning check the inbox",
        "every Monday at 9 UTC write a report",
        "every Monday in June at 9 write a report",
        "every Monday at 9 and on Friday write a report",
        "on the 31st of every month at 9 write a report",
        "every 0 minutes check the inbox",
        "every 5000 minutes check the inbox",
        "co drugi poniedziałek o 9 napisz raport",
        "co 2 tygodnie napisz raport",
        "codziennie o 9 oprócz niedzieli napisz raport",
        "codziennie o 9 z wyjątkiem niedzieli napisz raport",
        "co godzinę od 9 do 17 sprawdzaj skrzynkę",
        "codziennie o 9 do końca roku pisz raport",
        "w poniedziałki o 9 i w piątki o 17 napisz raport",
    ] {
        let e = kind(text);
        assert!(
            matches!(e, P::Unsupported { .. } | P::MoreThanOne),
            "{text}: {e:?}"
        );
    }
    for text in [
        "every Monday at 9 and 17 write a report",
        "every day at 9, 12 and 17 write a report",
        "every day at 9 - 17 write a report",
        "every Monday at 9 and every Friday at 17 write a report",
        "codziennie o 9 i 17 napisz raport",
        "codziennie o 9 i o 17 napisz raport",
    ] {
        assert_eq!(kind(text), P::MoreThanOne, "{text}");
    }
    for text in [
        "on Monday at 9 write a report",
        "tomorrow at 9 write a report",
        "w poniedziałek o 9 napisz raport",
        "w niedzielę o 9 napisz raport",
        "review every open PR at 9:00",
        "jeden Montag um 9 schreibe einen Bericht",
        "",
    ] {
        assert_eq!(kind(text), P::NotRepeating, "{text}");
    }
    for text in [
        "every week write a report",
        "write a weekly report at 9:00",
        "every month at 9 write a report",
        "co tydzień napisz raport",
    ] {
        assert_eq!(kind(text), P::MissingDay, "{text}");
    }
    for text in [
        "every day at 25 write it",
        "codziennie o 9:75 pisz",
        "every day at 13 pm go",
    ] {
        assert!(matches!(kind(text), P::BadTime { .. }), "{text}");
    }
    assert_eq!(kind("every Monday at 9"), P::MissingTask);
    assert_eq!(kind(&"every ".repeat(1_000)), P::TooLong);
}

#[test]
fn a_schedule_on_its_own() {
    assert_eq!(
        parse_when("every weekday at 9:00").unwrap(),
        weekdays("09:00")
    );
    assert_eq!(parse_when("codziennie o 9").unwrap(), daily("09:00"));
    assert_eq!(parse_when(" 0 9  * * 1-5 ").unwrap(), cron("0 9 * * 1-5"));
    assert!(parse_when("every day at 9 write a report").is_err());
}

/// Any text at all gives an answer, and what is accepted can be scheduled.
#[test]
fn odd_text_never_panics() {
    let words = [
        "every",
        "Monday",
        "at",
        "9",
        "and",
        "-",
        ",",
        "co",
        "w",
        "o",
        "17:00",
        "niedzielę",
        "1st",
        "of",
        "the",
        "month",
        "do",
        "od",
        "pm",
        "9am",
        "İ",
        "ß",
        "„każdy”",
        "daily",
        "…",
        "2",
        "hours",
    ];
    let mut seed = 7_u64;
    for _ in 0..20_000 {
        let mut text = String::new();
        for _ in 0..(seed % 9) {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            text.push_str(words[(seed >> 33) as usize % words.len()]);
            text.push(' ');
        }
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        if let Ok(p) = parse(&text) {
            assert!(Schedule::new(p.spec).compile().is_ok(), "{text}");
        }
    }
}
