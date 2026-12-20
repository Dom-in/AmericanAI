//! Schedules in plain words: "Every Monday at 9, summarise open PRs" or
//! "W każdy poniedziałek o 9 podsumuj otwarte PR-y".
//!
//! Everything happens here, in code: no model is asked, nothing leaves the
//! computer and reading a sentence costs nothing. The reader understands
//! English and Polish (with or without Polish accents).
//!
//! ## Refuse rather than guess
//!
//! A schedule that is read wrongly spends money at the wrong time, so the
//! reader only accepts what it can express exactly. A missing time, two
//! times, two schedules, "every other week", "except Fridays" or "until
//! June" are each a [`PhraseProblem`] the screen can explain, never a
//! silently simplified schedule. What it does not consume stays in the task
//! text, where the owner sees it before confirming.

mod en;
mod pl;
mod token;

use crate::schedule::{Schedule, ScheduleSpec, Weekday};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use token::{Token, tokens};

/// Longest sentence the reader looks at, in characters.
pub const MAX_CHARS: usize = 4_000;

/// The language a schedule was read in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhraseLanguage {
    English,
    Polish,
}

/// A sentence taken apart: when, and what is left of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phrase {
    pub spec: ScheduleSpec,
    /// The sentence without its schedule, as the owner wrote it.
    pub task: String,
    pub language: PhraseLanguage,
}

/// Why a sentence was not turned into a schedule.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PhraseProblem {
    #[error("no repeating day or interval was found (for example \"every Monday at 9\")")]
    NotRepeating,
    #[error("the day is missing (for example \"every week on Monday\")")]
    MissingDay,
    #[error("the time is missing (for example \"at 9:00\")")]
    MissingTime,
    #[error("it does not say what to do")]
    MissingTask,
    #[error("\"{text}\" is not a time of day")]
    BadTime { text: String },
    #[error("it has more than one schedule or time; make one automation for each")]
    MoreThanOne,
    #[error("\"{text}\" cannot be scheduled exactly")]
    Unsupported { text: String },
    #[error("it is longer than {MAX_CHARS} characters")]
    TooLong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Morning,
    Afternoon,
    Evening,
    Night,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum When {
    EveryMinutes(u32),
    EveryHours(u32),
    Daily(Option<Part>),
    Weekdays,
    Weekly(Vec<Weekday>),
    Monthly(u32),
}

impl When {
    fn interval(&self) -> bool {
        matches!(self, When::EveryMinutes(_) | When::EveryHours(_))
    }
}

/// A day or interval clause: tokens up to `end`.
#[derive(Debug, Clone)]
struct Clause {
    end: usize,
    when: When,
    /// Also an ordinary adjective ("a daily report"): counts only when the
    /// sentence has no other clause, or when a time stands next to it.
    weak: bool,
}

impl Clause {
    fn new(end: usize, when: When) -> Self {
        Self {
            end,
            when,
            weak: false,
        }
    }
}

/// A time of day: tokens up to `end`.
#[derive(Debug, Clone, Copy)]
struct Time {
    end: usize,
    hour: u32,
    minute: u32,
    /// A lone hour ("at 9"): also how "at 3 sites" begins.
    bare: bool,
    /// "am", "pm", "noon": a part of the day no longer changes the hour.
    fixed: bool,
}

/// `None`: nothing of the kind starts here.
type Read<T> = Option<Result<T, PhraseProblem>>;

/// A part of the day and the token after it.
type FoundPart = Option<(usize, Part)>;

/// What each language supplies.
struct Language {
    id: PhraseLanguage,
    /// A day or interval clause that starts at a token.
    clause: fn(&[Token<'_>], usize) -> Read<Clause>,
    /// A time of day that starts at a token.
    time: fn(&[Token<'_>], usize) -> Read<Time>,
    /// A part of the day that starts at a token, and where it ends.
    part: fn(&[Token<'_>], usize) -> FoundPart,
    /// Any form of a weekday.
    weekday: fn(&str) -> Option<Weekday>,
    joiner: fn(&str) -> bool,
    /// Words at a token that narrow the schedule ("until June", "from 9 to 17").
    limit: fn(&[Token<'_>], usize) -> bool,
    /// "weekly", "monthly": says it repeats, but not on which day.
    needs_day: fn(&str) -> bool,
}

/// A clause with the time that belongs to it.
struct Found {
    start: usize,
    end: usize,
    when: When,
    time: Option<(u32, u32)>,
    part: Option<Part>,
    weak: bool,
    language: &'static Language,
}

impl Found {
    fn complete(&self) -> bool {
        self.time.is_some() || self.when.interval()
    }
}

/// Read a sentence that says when and what.
pub fn parse(text: &str) -> Result<Phrase, PhraseProblem> {
    let phrase = read(text)?;
    if !phrase.task.chars().any(char::is_alphanumeric) {
        return Err(PhraseProblem::MissingTask);
    }
    Ok(phrase)
}

/// Read text that is only a schedule: a phrase with nothing left over, or a
/// five-field cron expression.
pub fn parse_when(text: &str) -> Result<ScheduleSpec, PhraseProblem> {
    let t = text.trim();
    if t.split_whitespace().count() == 5 && !t.chars().any(char::is_alphabetic) {
        return Ok(ScheduleSpec::Cron {
            expression: t.split_whitespace().collect::<Vec<_>>().join(" "),
        });
    }
    let phrase = read(t)?;
    if phrase.task.chars().any(char::is_alphanumeric) {
        return Err(PhraseProblem::Unsupported { text: phrase.task });
    }
    Ok(phrase.spec)
}

fn read(text: &str) -> Result<Phrase, PhraseProblem> {
    if text.chars().count() > MAX_CHARS {
        return Err(PhraseProblem::TooLong);
    }
    let toks = tokens(text);
    let mut found = Vec::new();
    for language in [&en::ENGLISH, &pl::POLISH] {
        let mut i = 0;
        while i < toks.len() {
            i = match (language.clause)(&toks, i) {
                Some(clause) => {
                    let clause = clause?;
                    let end = clause.end;
                    found.push(with_time(language, &toks, i, clause)?);
                    end
                }
                None => i + 1,
            };
        }
    }
    let mut chosen = choose(found, &toks)?;
    let mut cut = vec![(chosen.start, chosen.end)];
    if !chosen.complete() {
        let (start, end, time) = loose_time(&chosen, &toks)?;
        chosen.time = Some(time);
        cut.push((start, end));
    }
    let spec = to_spec(&chosen)?;
    // The bounds on intervals are the schedule's own.
    Schedule::new(spec.clone())
        .compile()
        .map_err(|_| unsupported(&toks, chosen.start, chosen.end))?;
    Ok(Phrase {
        spec,
        task: without(text, &toks, cut),
        language: chosen.language.id,
    })
}

/// The one schedule of the sentence.
fn choose(found: Vec<Found>, toks: &[Token<'_>]) -> Result<Found, PhraseProblem> {
    let only = |mut pool: Vec<Found>| match pool.len() {
        0 | 1 => Ok(pool.pop()),
        _ => Err(PhraseProblem::MoreThanOne),
    };
    let (weak, strong): (Vec<_>, Vec<_>) = found.into_iter().partition(|f| f.weak);
    let (complete, partial): (Vec<_>, Vec<_>) = strong.into_iter().partition(Found::complete);
    for pool in [complete, partial, weak] {
        if let Some(one) = only(pool)? {
            return Ok(one);
        }
    }
    let repeats = toks
        .iter()
        .any(|t| (en::ENGLISH.needs_day)(&t.word) || (pl::POLISH.needs_day)(&t.word));
    Err(if repeats {
        PhraseProblem::MissingDay
    } else {
        PhraseProblem::NotRepeating
    })
}

/// Attach the time that stands directly after or before a clause.
fn with_time(
    language: &'static Language,
    toks: &[Token<'_>],
    start: usize,
    clause: Clause,
) -> Result<Found, PhraseProblem> {
    let mut f = Found {
        start,
        end: clause.end,
        part: match clause.when {
            When::Daily(part) => part,
            _ => None,
        },
        when: clause.when,
        time: None,
        weak: clause.weak,
        language,
    };
    let part_after = (language.part)(toks, f.end);
    if f.when.interval() {
        // "every 2 hours at 9", "every hour in the morning".
        if part_after.is_some() || (language.time)(toks, f.end).is_some() {
            return Err(unsupported(toks, f.start, f.end + 2));
        }
    } else {
        if let Some((end, part)) = part_after {
            f.end = end;
            f.part = Some(part);
        }
        if let Some(time) = (language.time)(toks, f.end).transpose()? {
            f.end = time.end;
            if let Some((end, part)) = (language.part)(toks, f.end) {
                f.end = end;
                f.part = Some(part);
            }
            f.time = Some(clock(&time, f.part));
        } else {
            time_before(&mut f, toks)?;
        }
        f.weak &= f.time.is_none();
    }
    if !f.weak && narrowed(language, toks, f.end) {
        return Err(unsupported(toks, f.start, f.end + 2));
    }
    if f.time.is_some() && another_time(language, toks, f.end) {
        return Err(PhraseProblem::MoreThanOne);
    }
    Ok(f)
}

/// "At 9 every Monday", "o 7 wieczorem w każdy piątek".
fn time_before(f: &mut Found, toks: &[Token<'_>]) -> Result<(), PhraseProblem> {
    for k in f.start.saturating_sub(5)..f.start {
        let Some(time) = (f.language.time)(toks, k).transpose()? else {
            continue;
        };
        let part = (f.language.part)(toks, time.end);
        if part.map_or(time.end, |(end, _)| end) == f.start {
            f.start = k;
            f.part = part.map(|(_, p)| p).or(f.part);
            f.time = Some(clock(&time, f.part));
            return Ok(());
        }
    }
    Ok(())
}

/// The only time of the sentence, away from the day clause: where it starts
/// and ends, and the hour and minute. A lone hour counts only where it
/// cannot be something else ("at 3 sites").
fn loose_time(f: &Found, toks: &[Token<'_>]) -> Result<(usize, usize, (u32, u32)), PhraseProblem> {
    let language = f.language;
    let mut times = Vec::new();
    let mut k = 0;
    while k < toks.len() {
        if (f.start..f.end).contains(&k) {
            k = f.end;
            continue;
        }
        let Some(time) = (language.time)(toks, k).transpose()? else {
            k += 1;
            continue;
        };
        let part = (language.part)(toks, time.end);
        let closes = time.end >= toks.len() || toks[time.end - 1].stop;
        if !time.bare || closes || part.is_some() {
            let end = part.map_or(time.end, |(end, _)| end);
            let part = part.map(|(_, p)| p).or(f.part);
            times.push((k, end, clock(&time, part)));
        }
        k = time.end;
    }
    let found = match times.as_slice() {
        [] => return Err(PhraseProblem::MissingTime),
        [one] => *one,
        _ => return Err(PhraseProblem::MoreThanOne),
    };
    let (start, end, _) = found;
    // The clause itself may follow the time after a comma.
    if end != f.start {
        if narrowed(language, toks, end) {
            return Err(unsupported(toks, start, end + 2));
        }
        if another_time(language, toks, end) {
            return Err(PhraseProblem::MoreThanOne);
        }
    }
    Ok(found)
}

/// The words after a schedule change it: "until June", "on weekdays" after
/// "every 2 hours", "and on Friday".
fn narrowed(language: &Language, toks: &[Token<'_>], i: usize) -> bool {
    let next = at(toks, i);
    if (language.limit)(toks, i) || time_zone(next) {
        return true;
    }
    if (language.joiner)(next) {
        // "and every Friday at 17" is reported as a second schedule instead.
        let j = i + 1 + usize::from(matches!(at(toks, i + 1), "on" | "w" | "we"));
        return (language.weekday)(at(toks, j)).is_some();
    }
    matches!((language.clause)(toks, i), Some(Ok(c)) if !c.weak)
}

/// "at 9 and 17", "at 9, 12 and 17", "at 9 - 17".
fn another_time(language: &Language, toks: &[Token<'_>], i: usize) -> bool {
    let joined = |i| (language.joiner)(at(toks, i)) || at(toks, i) == "-";
    let j = i + usize::from(joined(i));
    if (language.time)(toks, j).is_some() {
        return true;
    }
    let number = at(toks, j).parse::<u32>().is_ok_and(|n| n <= 24);
    number && (j > i || joined(j + 1) || j + 1 >= toks.len() || toks[j].stop)
}

/// Schedules run in the owner's own zone; another one is not dropped quietly.
fn time_zone(word: &str) -> bool {
    matches!(
        word,
        "utc" | "gmt" | "cet" | "cest" | "bst" | "est" | "edt" | "cst" | "cdt" | "pst" | "pdt"
    )
}

/// The hour on a 24-hour clock: "at 7 in the evening" is 19.
fn clock(time: &Time, part: Option<Part>) -> (u32, u32) {
    let hour = match (part, time.hour) {
        _ if time.fixed => time.hour,
        (Some(Part::Afternoon | Part::Evening), h @ 1..=11) => h + 12,
        (Some(Part::Night), h @ 6..=11) => h + 12,
        (Some(Part::Night | Part::Evening), 12) => 0,
        (_, h) => h,
    };
    (hour, time.minute)
}

fn to_spec(f: &Found) -> Result<ScheduleSpec, PhraseProblem> {
    match f.when {
        When::EveryMinutes(minutes) => return Ok(ScheduleSpec::EveryMinutes { minutes }),
        When::EveryHours(hours) => return Ok(ScheduleSpec::EveryHours { hours }),
        _ => {}
    }
    let (h, m) = f.time.ok_or(PhraseProblem::MissingTime)?;
    let time = format!("{h:02}:{m:02}");
    Ok(match &f.when {
        When::Weekdays => ScheduleSpec::Weekdays { time },
        When::Weekly(days) => ScheduleSpec::Weekly {
            days: days.clone(),
            time,
        },
        When::Monthly(day) => ScheduleSpec::Cron {
            expression: format!("{m} {h} {day} * *"),
        },
        When::Daily(_) | When::EveryMinutes(_) | When::EveryHours(_) => {
            ScheduleSpec::DailyAt { time }
        }
    })
}

fn unsupported(toks: &[Token<'_>], start: usize, end: usize) -> PhraseProblem {
    let end = end.min(toks.len());
    PhraseProblem::Unsupported {
        text: joined_raw(&toks[start.min(end)..end]),
    }
}

fn joined_raw(toks: &[Token<'_>]) -> String {
    toks.iter().map(|t| t.raw).collect::<Vec<_>>().join(" ")
}

/// `text` without the given token ranges, tidied at the seams.
fn without(text: &str, toks: &[Token<'_>], mut cut: Vec<(usize, usize)>) -> String {
    cut.sort_unstable();
    let mut pieces = Vec::new();
    let mut from = 0;
    for (start, end) in cut {
        pieces.push(&text[from..toks[start].start]);
        from = toks[end - 1].end;
    }
    pieces.push(&text[from..]);
    let edge = |c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-' | '–' | '—');
    let joined = pieces
        .into_iter()
        .map(|p| p.trim_matches(edge))
        .filter(|p| p.chars().any(char::is_alphanumeric))
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

// ---- shared by the languages ------------------------------------------------

/// The word at a token, or nothing past the end.
fn at<'a>(toks: &'a [Token<'_>], i: usize) -> &'a str {
    toks.get(i).map_or("", |t| t.word.as_str())
}

/// `9`, `9:30`, and, when `dotted`, `9.30`. `None` when it is no time at all.
fn digits(word: &str, dotted: bool) -> Option<(&str, Option<&str>)> {
    let short = |s: &str| (1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let split = word
        .split_once(':')
        .or_else(|| word.split_once('.').filter(|_| dotted));
    match split {
        Some((h, m)) => (short(h) && short(m) && m.len() == 2).then_some((h, Some(m))),
        None => short(word).then_some((word, None)),
    }
}

/// Hour and minute in range, or the problem to report.
fn hour_minute(h: &str, m: Option<&str>) -> Result<(u32, u32), PhraseProblem> {
    match (h.parse(), m.unwrap_or("0").parse()) {
        (Ok(hour), Ok(minute)) if hour < 24 && minute < 60 => Ok((hour, minute)),
        _ => Err(PhraseProblem::BadTime {
            text: m.map_or_else(|| h.to_string(), |m| format!("{h}:{m}")),
        }),
    }
}

fn add_day(days: &mut Vec<Weekday>, day: Weekday) {
    if !days.contains(&day) {
        days.push(day);
    }
}

fn weekend() -> When {
    When::Weekly(vec![Weekday::Sat, Weekday::Sun])
}

/// Monday to Friday is its own preset; any other run of days is a list.
fn day_range(from: Weekday, to: Weekday) -> When {
    const WEEK: [Weekday; 7] = [
        Weekday::Mon,
        Weekday::Tue,
        Weekday::Wed,
        Weekday::Thu,
        Weekday::Fri,
        Weekday::Sat,
        Weekday::Sun,
    ];
    if (from, to) == (Weekday::Mon, Weekday::Fri) {
        return When::Weekdays;
    }
    let mut days = Vec::new();
    for day in WEEK.iter().cycle().skip_while(|d| **d != from) {
        days.push(*day);
        if *day == to {
            break;
        }
    }
    When::Weekly(days)
}

/// Days 29 to 31 do not exist in every month, so they would skip some.
fn month_day(toks: &[Token<'_>], start: usize, end: usize, day: u32) -> Read<Clause> {
    Some(if (1..=28).contains(&day) {
        Ok(Clause::new(end, When::Monthly(day)))
    } else {
        Err(unsupported(toks, start, end))
    })
}

#[cfg(test)]
#[path = "phrase_tests.rs"]
mod tests;
