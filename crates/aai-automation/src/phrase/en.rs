//! English: "every Monday and Thursday at 9", "weekdays at 8:30am",
//! "on the 1st of every month at noon", "every 2 hours".

use super::token::Token;
use super::{
    Clause, Language, Part, PhraseLanguage, PhraseProblem, Read, Time, When, add_day, at,
    day_range, digits, hour_minute, joined_raw, month_day, unsupported, weekend,
};
use crate::schedule::Weekday;

pub(super) static ENGLISH: Language = Language {
    id: PhraseLanguage::English,
    clause,
    time,
    part,
    weekday: |w| weekday(w).map(|(day, _)| day),
    joiner,
    limit,
    needs_day: |w| matches!(w, "weekly" | "monthly"),
};

fn joiner(w: &str) -> bool {
    matches!(w, "and" | "&" | "or")
}

/// A weekday, and whether it is a plural ("Mondays" repeats, "Monday" may not).
fn weekday(w: &str) -> Option<(Weekday, bool)> {
    let named = |w: &str| {
        Some(match w {
            "monday" | "mon" => Weekday::Mon,
            "tuesday" | "tue" | "tues" => Weekday::Tue,
            "wednesday" | "wed" => Weekday::Wed,
            "thursday" | "thu" | "thur" | "thurs" => Weekday::Thu,
            "friday" | "fri" => Weekday::Fri,
            "saturday" | "sat" => Weekday::Sat,
            "sunday" | "sun" => Weekday::Sun,
            _ => return None,
        })
    };
    named(w).map(|d| (d, false)).or_else(|| {
        let one = w.strip_suffix('s').filter(|w| w.ends_with("day"))?;
        named(one).map(|d| (d, true))
    })
}

fn number(w: &str) -> Option<u32> {
    Some(match w {
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "twelve" => 12,
        "fifteen" => 15,
        "twenty" => 20,
        "thirty" => 30,
        _ => return w.parse().ok(),
    })
}

/// `1st`, `15th`, `first`.
fn ordinal(w: &str) -> Option<u32> {
    Some(match w {
        "first" => 1,
        "second" => 2,
        "third" => 3,
        "fourth" => 4,
        "fifth" => 5,
        "tenth" => 10,
        "fifteenth" => 15,
        _ => {
            return ["st", "nd", "rd", "th"]
                .iter()
                .find_map(|s| w.strip_suffix(s))
                .and_then(|n| n.parse().ok());
        }
    })
}

fn month(w: &str) -> bool {
    matches!(
        w,
        "january"
            | "february"
            | "march"
            | "april"
            | "may"
            | "june"
            | "july"
            | "august"
            | "september"
            | "october"
            | "november"
            | "december"
    )
}

/// "Monday", "Monday and Thursday", "Mon, Wed and every Friday". Returns the
/// days, the end, and whether every day is a plural.
fn days(toks: &[Token<'_>], i: usize) -> Option<(Vec<Weekday>, usize, bool)> {
    let (first, mut plural) = weekday(at(toks, i))?;
    let mut list = vec![first];
    let mut end = i + 1;
    loop {
        let mut j = end + usize::from(joiner(at(toks, end)));
        while matches!(at(toks, j), "every" | "each" | "on") {
            j += 1;
        }
        let Some((day, p)) = weekday(at(toks, j)) else {
            return Some((list, end, plural));
        };
        add_day(&mut list, day);
        plural &= p;
        end = j + 1;
    }
}

/// "Monday to Friday", "Mon-Fri", "from Monday through Thursday".
fn range(toks: &[Token<'_>], i: usize) -> Option<(When, usize)> {
    if let Some((a, b)) = at(toks, i).split_once('-') {
        return Some((day_range(weekday(a)?.0, weekday(b)?.0), i + 1));
    }
    let i = i + usize::from(at(toks, i) == "from");
    let (from, _) = weekday(at(toks, i))?;
    if !matches!(at(toks, i + 1), "to" | "through" | "thru" | "till" | "-") {
        return None;
    }
    let (to, _) = weekday(at(toks, i + 2))?;
    Some((day_range(from, to), i + 3))
}

/// "[the] 1st [day] of every month".
fn day_of_month(toks: &[Token<'_>], i: usize) -> Read<Clause> {
    let mut j = i + usize::from(at(toks, i) == "the");
    let day = ordinal(at(toks, j))?;
    j += 1;
    j += usize::from(at(toks, j) == "day");
    let monthly = at(toks, j) == "of"
        && matches!(at(toks, j + 1), "every" | "each" | "the")
        && at(toks, j + 2) == "month";
    if monthly {
        month_day(toks, i, j + 3, day)
    } else {
        None
    }
}

/// What follows "every week" or "weekly": "on Monday".
fn weekly(toks: &[Token<'_>], i: usize) -> Option<Clause> {
    let i = i + usize::from(at(toks, i) == "on");
    if let Some((when, end)) = range(toks, i) {
        return Some(Clause::new(end, when));
    }
    let (list, end, _) = days(toks, i)?;
    Some(Clause::new(end, When::Weekly(list)))
}

/// What follows "every month" or "monthly": "on the 1st", "on day 5".
fn monthly(toks: &[Token<'_>], start: usize, i: usize) -> Read<Clause> {
    let on = at(toks, i) == "on";
    let mut j = i + usize::from(on);
    j += usize::from(at(toks, j) == "the");
    let said_day = at(toks, j) == "day";
    j += usize::from(said_day);
    let word = at(toks, j);
    let day = ordinal(word).or_else(|| number(word).filter(|_| on || said_day))?;
    let end = j + 1 + usize::from(at(toks, j + 1) == "day");
    month_day(toks, start, end, day)
}

/// Anything "every other ..." or "every 2 ..." can count.
fn unit(w: &str) -> bool {
    matches!(
        w.strip_suffix('s').unwrap_or(w),
        "day"
            | "weekday"
            | "week"
            | "weekend"
            | "month"
            | "quarter"
            | "year"
            | "hour"
            | "minute"
            | "morning"
            | "evening"
            | "night"
    ) || weekday(w).is_some()
}

fn clause(toks: &[Token<'_>], start: usize) -> Read<Clause> {
    let i = start + usize::from(at(toks, start) == "on");
    if let Some((when, end)) = range(toks, i) {
        return Some(Ok(Clause::new(end, when)));
    }
    if let Some(found) = day_of_month(toks, i) {
        return Some(found);
    }
    let done = |when| Some(Ok(Clause::new(i + 1, when)));
    let adjective = |when| {
        Some(Ok(Clause {
            end: i + 1,
            when,
            weak: true,
        }))
    };
    match at(toks, i) {
        "every" | "each" => every(toks, start, i + 1),
        "weekdays" | "workdays" => done(When::Weekdays),
        "weekends" => done(weekend()),
        "daily" => adjective(When::Daily(None)),
        "hourly" => adjective(When::EveryHours(1)),
        "weekly" => weekly(toks, i + 1).map(Ok),
        "monthly" => monthly(toks, start, i + 1),
        _ => {
            let (list, end, plural) = days(toks, i)?;
            plural.then(|| Ok(Clause::new(end, When::Weekly(list))))
        }
    }
}

/// What follows "every".
fn every(toks: &[Token<'_>], start: usize, i: usize) -> Read<Clause> {
    let i = i + usize::from(at(toks, i) == "single");
    if let Some(found) = weekly(toks, i) {
        return Some(Ok(found));
    }
    if let Some(found) = day_of_month(toks, i) {
        return Some(found);
    }
    let done = |when| Some(Ok(Clause::new(i + 1, when)));
    let refuse = |end| Some(Err(unsupported(toks, start, end)));
    let next = at(toks, i + 1);
    match at(toks, i) {
        "day" => done(When::Daily(None)),
        "weekday" | "workday" => done(When::Weekdays),
        "working" | "business" | "work" if next == "day" => {
            Some(Ok(Clause::new(i + 2, When::Weekdays)))
        }
        "weekend" => done(weekend()),
        "morning" => done(When::Daily(Some(Part::Morning))),
        "afternoon" => done(When::Daily(Some(Part::Afternoon))),
        "evening" => done(When::Daily(Some(Part::Evening))),
        "night" => done(When::Daily(Some(Part::Night))),
        "hour" => done(When::EveryHours(1)),
        "minute" => done(When::EveryMinutes(1)),
        "week" => Some(weekly(toks, i + 1).ok_or(PhraseProblem::MissingDay)),
        "month" => monthly(toks, start, i + 1).or(Some(Err(PhraseProblem::MissingDay))),
        "quarter" | "year" => refuse(i + 1),
        word if word == "other" || ordinal(word).is_some() => {
            unit(next).then(|| Err(unsupported(toks, start, i + 2)))
        }
        word => {
            let n = number(word)?;
            match next.strip_suffix('s').unwrap_or(next) {
                "minute" | "min" => Some(Ok(Clause::new(i + 2, When::EveryMinutes(n)))),
                "hour" | "hr" | "h" => Some(Ok(Clause::new(i + 2, When::EveryHours(n)))),
                _ if unit(next) => refuse(i + 2),
                _ => None,
            }
        }
    }
}

fn part(toks: &[Token<'_>], i: usize) -> Option<(usize, Part)> {
    let j = match (at(toks, i), at(toks, i + 1)) {
        ("in", "the") => i + 2,
        ("at", "night") => i + 1,
        _ => i,
    };
    let part = match at(toks, j) {
        "morning" | "mornings" => Part::Morning,
        "afternoon" | "afternoons" => Part::Afternoon,
        "evening" | "evenings" => Part::Evening,
        "night" | "nights" => Part::Night,
        _ => return None,
    };
    Some((j + 1, part))
}

/// "at 9", "at 9:30", "9:30", "9am", "at 9 p.m.", "at noon".
fn time(toks: &[Token<'_>], i: usize) -> Read<Time> {
    let said = matches!(at(toks, i), "at" | "@");
    let j = i + usize::from(said);
    let word = at(toks, j);
    let named = match word {
        "noon" | "midday" if said => Some(12),
        "midnight" if said => Some(0),
        _ => None,
    };
    if let Some(hour) = named {
        return Some(Ok(Time {
            end: j + 1,
            hour,
            minute: 0,
            bare: false,
            fixed: true,
        }));
    }
    let mut end = j + 1;
    let (digit_part, mut pm) = match glued_half(word) {
        Some((rest, pm)) => (rest, Some(pm)),
        None => (word, None),
    };
    let (h, m) = digits(digit_part, said || pm.is_some())?;
    if pm.is_none() {
        pm = half(at(toks, end));
        end += usize::from(pm.is_some());
    }
    end += usize::from(at(toks, end) == "o'clock");
    if !said && pm.is_none() && m.is_none() {
        return None;
    }
    let bad = || PhraseProblem::BadTime {
        text: joined_raw(&toks[j..end]),
    };
    Some(hour_minute(h, m).and_then(|(hour, minute)| {
        let hour = match pm {
            None => hour,
            Some(pm) if (1..=12).contains(&hour) => hour % 12 + if pm { 12 } else { 0 },
            Some(_) => return Err(bad()),
        };
        Ok(Time {
            end,
            hour,
            minute,
            bare: pm.is_none() && m.is_none(),
            fixed: pm.is_some(),
        })
    }))
}

/// Whether a word means "pm" (`true`) or "am".
fn half(w: &str) -> Option<bool> {
    match w {
        "am" | "a.m" => Some(false),
        "pm" | "p.m" => Some(true),
        _ => None,
    }
}

/// `9am` as `9` and "am".
fn glued_half(w: &str) -> Option<(&str, bool)> {
    let digits_end = w.rfind(|c: char| c.is_ascii_digit())? + 1;
    let (clock, rest) = w.split_at(digits_end);
    Some((clock, half(rest)?))
}

fn limit(toks: &[Token<'_>], i: usize) -> bool {
    let next = at(toks, i + 1);
    match at(toks, i) {
        "until" | "till" | "except" | "excluding" | "starting" | "between" | "unless" => true,
        "but" => next == "not",
        "from" | "for" | "to" => {
            digits(next, true).is_some()
                || number(next).is_some()
                || weekday(next).is_some()
                || month(next)
                || matches!(
                    next,
                    "now" | "today" | "tomorrow" | "next" | "noon" | "midnight"
                )
        }
        "in" | "during" => month(next),
        _ => false,
    }
}
