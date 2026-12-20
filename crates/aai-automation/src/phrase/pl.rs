//! Polish: "w każdy poniedziałek o 9", "codziennie o 8:30", "w dni robocze
//! o 9 rano", "co 2 godziny", "pierwszego dnia każdego miesiąca o 10".
//! Words are compared without accents, so "kazdy poniedzialek" works too.

use super::token::Token;
use super::{
    Clause, Language, Part, PhraseLanguage, PhraseProblem, Read, Time, When, add_day, at,
    day_range, digits, hour_minute, month_day, unsupported, weekend,
};
use crate::schedule::Weekday;

pub(super) static POLISH: Language = Language {
    id: PhraseLanguage::Polish,
    clause,
    time,
    part,
    weekday,
    joiner,
    limit,
    needs_day: |w| matches!(w, "cotygodniowo" | "comiesiecznie"),
};

fn joiner(w: &str) -> bool {
    matches!(w, "i" | "oraz" | "lub" | "&")
}

fn weekday(w: &str) -> Option<Weekday> {
    Some(match w {
        "poniedzialek" | "poniedzialku" | "poniedzialki" | "pon" => Weekday::Mon,
        "wtorek" | "wtorku" | "wtorki" | "wt" => Weekday::Tue,
        "sroda" | "srode" | "srody" | "sr" => Weekday::Wed,
        "czwartek" | "czwartku" | "czwartki" | "czw" => Weekday::Thu,
        "piatek" | "piatku" | "piatki" | "pt" => Weekday::Fri,
        "sobota" | "sobote" | "soboty" | "sob" => Weekday::Sat,
        "niedziela" | "niedziele" | "niedzieli" | "niedz" | "nd" => Weekday::Sun,
        _ => return None,
    })
}

/// "w poniedziałki" repeats, "w poniedziałek" is one day. Without its accent
/// "niedziele" could be either and is read as the plural it spells.
fn plural(t: &Token<'_>) -> bool {
    matches!(
        t.word.as_str(),
        "poniedzialki" | "wtorki" | "srody" | "czwartki" | "piatki" | "soboty"
    ) || (t.word == "niedziele" && !t.raw.to_lowercase().ends_with('ę'))
}

fn each(w: &str) -> bool {
    matches!(
        w,
        "co" | "kazdy" | "kazda" | "kazde" | "kazdego" | "kazdej" | "kazdym"
    )
}

fn preposition(w: &str) -> bool {
    matches!(w, "w" | "we")
}

fn number(w: &str) -> Option<u32> {
    Some(match w {
        "dwa" | "dwie" => 2,
        "trzy" => 3,
        "cztery" => 4,
        "piec" => 5,
        "szesc" => 6,
        "osiem" => 8,
        "dziesiec" => 10,
        "dwanascie" => 12,
        "pietnascie" => 15,
        "dwadziescia" => 20,
        "trzydziesci" => 30,
        _ => return w.parse().ok(),
    })
}

/// "1", "1-go", "pierwszego".
fn ordinal(w: &str) -> Option<u32> {
    Some(match w {
        "pierwszego" => 1,
        "drugiego" => 2,
        "trzeciego" => 3,
        "czwartego" => 4,
        "piatego" => 5,
        "dziesiatego" => 10,
        "pietnastego" => 15,
        _ => {
            return ["-go", "-ego", "go", "ego", ""]
                .iter()
                .find_map(|s| w.strip_suffix(s)?.parse().ok());
        }
    })
}

/// The hour in "o dziewiątej".
fn hour_word(w: &str) -> Option<u32> {
    Some(match w {
        "pierwszej" => 1,
        "drugiej" => 2,
        "trzeciej" => 3,
        "czwartej" => 4,
        "piatej" => 5,
        "szostej" => 6,
        "siodmej" => 7,
        "osmej" => 8,
        "dziewiatej" => 9,
        "dziesiatej" => 10,
        "jedenastej" => 11,
        "dwunastej" => 12,
        "trzynastej" => 13,
        "czternastej" => 14,
        "pietnastej" => 15,
        "szesnastej" => 16,
        "siedemnastej" => 17,
        "osiemnastej" => 18,
        "dziewietnastej" => 19,
        "dwudziestej" => 20,
        _ => return None,
    })
}

/// A month in the forms that follow "w", "od" and "do".
fn month(w: &str) -> bool {
    matches!(
        w,
        "styczniu"
            | "stycznia"
            | "lutym"
            | "lutego"
            | "marcu"
            | "marca"
            | "kwietniu"
            | "kwietnia"
            | "maju"
            | "maja"
            | "czerwcu"
            | "czerwca"
            | "lipcu"
            | "lipca"
            | "sierpniu"
            | "sierpnia"
            | "wrzesniu"
            | "wrzesnia"
            | "pazdzierniku"
            | "pazdziernika"
            | "listopadzie"
            | "listopada"
            | "grudniu"
            | "grudnia"
    )
}

/// "poniedziałek", "poniedziałki i środy", "poniedziałek oraz w czwartek".
fn days(toks: &[Token<'_>], i: usize) -> Option<(Vec<Weekday>, usize, bool)> {
    let mut list = vec![weekday(at(toks, i))?];
    let mut all_plural = plural(&toks[i]);
    let mut end = i + 1;
    loop {
        let mut j = end + usize::from(joiner(at(toks, end)));
        while preposition(at(toks, j)) || each(at(toks, j)) {
            j += 1;
        }
        let Some(day) = weekday(at(toks, j)) else {
            return Some((list, end, all_plural));
        };
        add_day(&mut list, day);
        all_plural &= plural(&toks[j]);
        end = j + 1;
    }
}

/// "od poniedziałku do piątku", "pon-pt".
fn range(toks: &[Token<'_>], i: usize) -> Option<(When, usize)> {
    if let Some((a, b)) = at(toks, i).split_once('-') {
        return Some((day_range(weekday(a)?, weekday(b)?), i + 1));
    }
    let i = i + usize::from(at(toks, i) == "od");
    let from = weekday(at(toks, i))?;
    if !matches!(at(toks, i + 1), "do" | "-") {
        return None;
    }
    Some((day_range(from, weekday(at(toks, i + 2))?), i + 3))
}

/// "1. dnia każdego miesiąca", "pierwszego dnia miesiąca".
fn day_of_month(toks: &[Token<'_>], i: usize) -> Read<Clause> {
    let day = ordinal(at(toks, i))?;
    let mut j = i + 1;
    let said_day = at(toks, j) == "dnia";
    j += usize::from(said_day);
    let said_each = each(at(toks, j));
    j += usize::from(said_each);
    if at(toks, j) == "miesiaca" && (said_day || said_each) {
        month_day(toks, i, j + 1, day)
    } else {
        None
    }
}

/// Anything "co drugi ..." or "co 2 ..." can count.
fn unit(w: &str) -> bool {
    matches!(
        w,
        "dzien"
            | "dnia"
            | "dni"
            | "tydzien"
            | "tygodnia"
            | "tygodnie"
            | "tygodni"
            | "miesiac"
            | "miesiaca"
            | "miesiace"
            | "miesiecy"
            | "kwartal"
            | "kwartaly"
            | "rok"
            | "lata"
            | "weekend"
            | "godzine"
            | "minute"
    ) || weekday(w).is_some()
}

fn clause(toks: &[Token<'_>], start: usize) -> Read<Clause> {
    let said = preposition(at(toks, start));
    let i = start + usize::from(said);
    if let Some((when, end)) = range(toks, i) {
        return Some(Ok(Clause::new(end, when)));
    }
    if let Some(found) = day_of_month(toks, i) {
        return Some(found);
    }
    match at(toks, i) {
        word if each(word) => every(toks, start, i + 1),
        "codziennie" => Some(Ok(Clause::new(i + 1, When::Daily(None)))),
        "dni" if said && matches!(at(toks, i + 1), "robocze" | "powszednie") => {
            Some(Ok(Clause::new(i + 2, When::Weekdays)))
        }
        "weekendy" => Some(Ok(Clause::new(i + 1, weekend()))),
        _ => {
            let (list, end, plural) = days(toks, i)?;
            (said && plural).then(|| Ok(Clause::new(end, When::Weekly(list))))
        }
    }
}

/// What follows "co" or "każdy".
fn every(toks: &[Token<'_>], start: usize, i: usize) -> Read<Clause> {
    if let Some((list, end, _)) = days(toks, i) {
        return Some(Ok(Clause::new(end, When::Weekly(list))));
    }
    if let Some(found) = day_of_month(toks, i) {
        return Some(found);
    }
    let done = |when| Some(Ok(Clause::new(i + 1, when)));
    let refuse = |end| Some(Err(unsupported(toks, start, end)));
    let next = at(toks, i + 1);
    match at(toks, i) {
        "dzien" | "dnia"
            if matches!(next, "roboczy" | "roboczego" | "powszedni" | "powszedniego") =>
        {
            Some(Ok(Clause::new(i + 2, When::Weekdays)))
        }
        "dzien" | "dnia" => done(When::Daily(None)),
        "rano" | "ranek" | "ranka" | "poranek" | "poranka" => {
            done(When::Daily(Some(Part::Morning)))
        }
        "popoludnie" | "popoludnia" => done(When::Daily(Some(Part::Afternoon))),
        "wieczor" | "wieczora" | "wieczoru" => done(When::Daily(Some(Part::Evening))),
        "noc" | "nocy" => done(When::Daily(Some(Part::Night))),
        "weekend" | "weekendu" => done(weekend()),
        "godzine" | "godzina" | "godziny" => done(When::EveryHours(1)),
        "minute" | "minuta" | "minuty" => done(When::EveryMinutes(1)),
        "tydzien" | "tygodnia" => {
            let j = i + 1 + usize::from(preposition(next));
            let found = range(toks, j)
                .or_else(|| days(toks, j).map(|(list, end, _)| (When::Weekly(list), end)));
            Some(
                found
                    .map(|(when, end)| Clause::new(end, when))
                    .ok_or(PhraseProblem::MissingDay),
            )
        }
        "miesiac" | "miesiaca" => match ordinal(next) {
            Some(day) => {
                let end = i + 2 + usize::from(at(toks, i + 2) == "dnia");
                month_day(toks, start, end, day)
            }
            None => Some(Err(PhraseProblem::MissingDay)),
        },
        "kwartal" | "rok" | "roku" => refuse(i + 1),
        "drugi" | "druga" | "drugie" | "drugiego" | "trzeci" | "trzecia" | "trzecie" => {
            unit(next).then(|| Err(unsupported(toks, start, i + 2)))
        }
        word => {
            let n = number(word)?;
            match next {
                "minut" | "minuty" | "minute" | "min" => {
                    Some(Ok(Clause::new(i + 2, When::EveryMinutes(n))))
                }
                "godzin" | "godziny" | "godzine" | "godz" | "h" => {
                    Some(Ok(Clause::new(i + 2, When::EveryHours(n))))
                }
                _ if unit(next) => refuse(i + 2),
                _ => None,
            }
        }
    }
}

fn part(toks: &[Token<'_>], i: usize) -> Option<(usize, Part)> {
    Some(match (at(toks, i), at(toks, i + 1)) {
        ("rano", _) => (i + 1, Part::Morning),
        ("wieczorem", _) => (i + 1, Part::Evening),
        ("po", "poludniu") => (i + 2, Part::Afternoon),
        ("w", "nocy") => (i + 2, Part::Night),
        _ => return None,
    })
}

/// "o 9", "o 9.30", "o godz. 9", "o dziewiątej", "9:30", "w południe".
fn time(toks: &[Token<'_>], i: usize) -> Read<Time> {
    let exact = |end, hour, fixed| {
        Some(Ok(Time {
            end,
            hour,
            minute: 0,
            bare: false,
            fixed,
        }))
    };
    match (at(toks, i), at(toks, i + 1)) {
        ("w", "poludnie") => return exact(i + 2, 12, true),
        ("o", "polnocy") => return exact(i + 2, 0, true),
        _ => {}
    }
    let said = at(toks, i) == "o";
    let mut j = i + usize::from(said);
    let hour_said = said && matches!(at(toks, j), "godz" | "godzinie");
    j += usize::from(hour_said);
    let word = at(toks, j);
    if said && let Some(hour) = hour_word(word) {
        return exact(j + 1, hour, false);
    }
    let (h, m) = digits(word, said)?;
    if !said && m.is_none() {
        return None;
    }
    Some(hour_minute(h, m).map(|(hour, minute)| Time {
        end: j + 1,
        hour,
        minute,
        bare: m.is_none() && !hour_said,
        fixed: false,
    }))
}

fn limit(toks: &[Token<'_>], i: usize) -> bool {
    let next = at(toks, i + 1);
    match at(toks, i) {
        "oprocz" | "poza" | "miedzy" | "pomiedzy" | "chyba" => true,
        "z" => next == "wyjatkiem",
        "od" | "do" | "przez" => {
            digits(next, true).is_some()
                || number(next).is_some()
                || weekday(next).is_some()
                || month(next)
                || hour_word(next).is_some()
                || matches!(
                    next,
                    "konca" | "jutra" | "dzis" | "dzisiaj" | "teraz" | "polnocy"
                )
        }
        "w" | "we" => month(next),
        _ => false,
    }
}
