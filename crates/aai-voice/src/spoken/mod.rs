//! Written text made ready for a voice: amounts, dates, units, versions and
//! signs become words. Without this the voice skips a "€", turns "15%" into
//! "500 percent" and reads "1250" as "90".

mod numbers;
mod tables;

use numbers::{LARGEST, form, words};
use regex::{Captures, Regex};
use std::sync::LazyLock;

/// The languages the app speaks itself, with words for numbers and signs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    Pl,
    Sv,
    De,
    Es,
    Fr,
    Uk,
    Pt,
}

impl Lang {
    pub const ALL: [Self; 8] = [
        Self::En,
        Self::Pl,
        Self::Sv,
        Self::De,
        Self::Es,
        Self::Fr,
        Self::Uk,
        Self::Pt,
    ];

    /// From a tag such as "pl" or "pt-BR".
    pub fn of(tag: &str) -> Option<Self> {
        let short = tag.split(['-', '_']).next()?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|l| l.tag() == short)
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Pl => "pl",
            Self::Sv => "sv",
            Self::De => "de",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::Uk => "uk",
            Self::Pt => "pt",
        }
    }
}

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(&$pattern).expect("a fixed pattern"));
    };
}

const NUMBER: &str = r"\d{1,3}(?:[ .,]\d{3})+(?:[.,]\d{1,2})?|\d+(?:[.,]\d+)?";
const SIGNS: &str = r"zł|PLN|€|EUR|\$|USD|£|GBP|₴|UAH|kr|SEK|BRL";
re!(
    ISO_DATE,
    r"\b((?:19|20)\d\d)-(0[1-9]|1[0-2])-(0[1-9]|[12]\d|3[01])\b"
);
re!(SIGN_FIRST, format!(r"(R\$|\$|€|£)\s?({NUMBER})"));
re!(SIGN_LAST, format!(r"({NUMBER})\s?({SIGNS})(\W|$)"));
re!(
    UNIT,
    format!(r"({NUMBER})\s?(%|°C|km/h|kB|KB|MB|GB|TB|km|kg|ms|min|godz|h|s)(\W|$)")
);
re!(VERSION, r"\bv?(\d+(?:\.\d+){2,})\b");
re!(HASH, r"#(\d+)");
re!(MINUS, r"(^|[\s(])[-−](\d)");
re!(RANGE, r"(\d)\s?[–-]\s?(\d)");
re!(ORDINAL, r"(\d)\.(\s\p{Ll})");
re!(TIME, r"\b\d{1,2}:\d{2}\b");
// Names begin small after the point; "end.Next" is a missing space.
re!(FILE_END, r"([\p{L}\d_-])\.([a-z][a-z0-9]{0,4})\b");
re!(PLAIN_NUMBER, NUMBER);
re!(
    POLISH_DATE,
    r"\b([12]?\d|3[01])\s(stycznia|lutego|marca|kwietnia|maja|czerwca|lipca|sierpnia|września|października|listopada|grudnia)(?:\s((?:19|20)\d\d)(\sroku)?)?\b"
);
re!(SPACES, r"\s+");

/// `lang` is the language the text is written in.
pub fn prepare(text: &str, lang: Lang) -> String {
    let say = tables::say(lang);
    let mut out = text.replace(['\u{a0}', '\u{202f}'], " ");
    for (short, long) in say.short {
        out = replace_word(&out, short, long);
    }
    out = ISO_DATE
        .replace_all(&out, |c: &Captures| {
            let month = number_of(&c[2]) as usize;
            say.date
                .replace("{d}", &number_of(&c[3]).to_string())
                .replace("{m}", say.months.split(' ').nth(month - 1).unwrap_or(""))
                .replace("{y}", &c[1])
        })
        .into_owned();
    if lang == Lang::Pl {
        out = POLISH_DATE.replace_all(&out, polish_date).into_owned();
    }
    if matches!(lang, Lang::Pl | Lang::Uk) {
        // "2. punkt": the bare number sounds better than a sentence end.
        out = ORDINAL.replace_all(&out, "${1}${2}").into_owned();
    }
    out = VERSION
        .replace_all(&out, |c: &Captures| {
            let parts = c[1].split('.').map(|n| Amount::read(n, lang).whole);
            let said = parts.map(|n| n.map_or_else(String::new, |n| words(n, lang)));
            said.collect::<Vec<_>>().join(&format!(" {} ", say.dot))
        })
        .into_owned();
    out = HASH
        .replace_all(&out, format!("{} ${{1}}", say.number))
        .into_owned();
    out = MINUS
        .replace_all(&out, format!("${{1}}{} ${{2}}", say.minus))
        .into_owned();
    out = SIGN_FIRST
        .replace_all(&out, |c: &Captures| money(&c[2], &c[1], lang))
        .into_owned();
    out = SIGN_LAST
        .replace_all(&out, |c: &Captures| money(&c[1], &c[2], lang) + &c[3])
        .into_owned();
    out = UNIT
        .replace_all(&out, |c: &Captures| {
            let amount = Amount::read(&c[1], lang);
            let names = say.units.iter().find(|(unit, _)| *unit == &c[2]);
            let name = names.map_or("", |(_, names)| amount.noun(names, lang));
            format!("{} {name}{}", amount.said(lang, true), &c[3])
        })
        .into_owned();
    out = RANGE
        .replace_all(&out, format!("${{1}} {} ${{2}}", say.to))
        .into_owned();
    out = FILE_END
        .replace_all(&out, format!("${{1}} {} ${{2}}", say.dot))
        .into_owned();
    out = other_numbers(&out, lang);
    for (sign, word) in [
        ("&", say.and),
        ("+", say.plus),
        ("=", say.equals),
        ("~", say.about),
        ("≈", say.about),
    ] {
        out = out.replace(sign, &format!(" {word} "));
    }
    out = out.replace(['→', '⇒', '|', '•'], ", ").replace(
        [
            '_', '*', '`', '\\', '^', '<', '>', '{', '}', '[', ']', '(', ')',
        ],
        " ",
    );
    SPACES
        .replace_all(&out, " ")
        .replace(" ,", ",")
        .replace(" .", ".")
        .trim()
        .to_string()
}

fn polish_date(c: &Captures) -> String {
    let of = |digits: &str| numbers::polish_of(number_of(digits));
    let mut said = format!(
        "{} {}",
        of(&c[1]).unwrap_or_else(|| c[1].to_string()),
        &c[2]
    );
    if let Some(year) = c.get(3) {
        said += " ";
        said += &of(year.as_str()).unwrap_or_else(|| year.as_str().to_string());
        said += c.get(4).map_or("", |_| " roku");
    }
    said
}

/// Replace a short form, but not inside another word.
fn replace_word(text: &str, short: &str, long: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(short) {
        let (before, from) = rest.split_at(at);
        let after = &from[short.len()..];
        out.push_str(before);
        let inside = (short.starts_with(char::is_alphanumeric)
            && out.chars().next_back().is_some_and(char::is_alphanumeric))
            || (short.ends_with(char::is_alphanumeric) && after.starts_with(char::is_alphanumeric));
        out.push_str(if inside { short } else { long });
        // The point of a short form also ends the sentence when nothing follows.
        if !inside && short.ends_with('.') && after.trim().is_empty() {
            out.push('.');
        }
        rest = after;
    }
    out + rest
}

fn number_of(digits: &str) -> u64 {
    digits.parse().unwrap_or(0)
}

/// A number as written: "1 250,50", "1,250.50", "3,5".
struct Amount {
    whole: Option<u64>,
    /// Written with separators between the thousands.
    grouped: bool,
    digits: String,
    fraction: Option<String>,
}

impl Amount {
    fn read(text: &str, lang: Lang) -> Self {
        let pieces: Vec<&str> = text.split(|c: char| !c.is_ascii_digit()).collect();
        let marks: Vec<char> = text.chars().filter(|c| !c.is_ascii_digit()).collect();
        let decimal = if lang == Lang::En { '.' } else { ',' };
        // The last mark starts the fraction when no three digits follow, when it differs from
        // the marks before, or when it is alone and this language's decimal sign.
        let fraction = marks.split_last().is_some_and(|(last, before)| {
            *last != ' '
                && (pieces.last().is_some_and(|p| p.len() != 3)
                    || (!before.is_empty() && before.iter().all(|m| m != last))
                    || (before.is_empty() && *last == decimal))
        });
        let whole = &pieces[..pieces.len() - usize::from(fraction)];
        let digits = whole.concat();
        let leading_zero = digits.len() > 1 && digits.starts_with('0');
        Self {
            whole: digits
                .parse()
                .ok()
                .filter(|n| *n <= LARGEST && !leading_zero),
            grouped: whole.len() > 1,
            digits,
            fraction: pieces.last().filter(|_| fraction).map(ToString::to_string),
        }
    }

    /// `counted`: something is counted, so it is no year.
    fn said(&self, lang: Lang, counted: bool) -> String {
        let bare = !counted && !self.grouped && self.fraction.is_none();
        let whole = match self.whole {
            // Small numbers and years the voice reads well by itself, and with the right ending.
            Some(n) if n < 100 || (bare && (1900..2100).contains(&n)) => n.to_string(),
            Some(n) => words(n, lang),
            None => one_by_one(&self.digits),
        };
        let point = tables::say(lang).point;
        match &self.fraction {
            None => whole,
            Some(f) if f.len() <= 2 && !f.starts_with('0') => format!("{whole} {point} {f}"),
            Some(f) => format!("{whole} {point} {}", one_by_one(f)),
        }
    }

    fn noun(&self, forms: &[&'static str; 3], lang: Lang) -> &'static str {
        match (self.whole, &self.fraction) {
            (Some(n), None) => forms[form(n, lang)],
            // A part takes the middle form there: "3,5 godziny".
            (_, Some(_)) if matches!(lang, Lang::Pl | Lang::Uk) => forms[1],
            _ => forms[2],
        }
    }
}

fn one_by_one(digits: &str) -> String {
    digits
        .chars()
        .map(String::from)
        .collect::<Vec<_>>()
        .join(" ")
}

fn money(amount: &str, sign: &str, lang: Lang) -> String {
    let currency = match sign {
        "€" | "EUR" => 0,
        "$" | "USD" => 1,
        "£" | "GBP" => 2,
        "zł" | "PLN" => 3,
        "₴" | "UAH" => 4,
        "kr" | "SEK" => 5,
        _ => 6,
    };
    let (major, minor) = &tables::say(lang).money[currency];
    let mut amount = Amount::read(amount, lang);
    // The two digits after the mark are small change: "12,50 zł".
    let change = amount
        .fraction
        .take_if(|f| f.len() == 2)
        .map(|f| number_of(&f))
        .filter(|c| *c > 0);
    let whole = format!("{} {}", amount.said(lang, true), amount.noun(major, lang));
    match change {
        Some(c) if amount.whole == Some(0) => format!("{c} {}", minor[form(c, lang)]),
        Some(c) => format!(
            "{whole} {} {c} {}",
            tables::say(lang).and,
            minor[form(c, lang)]
        ),
        None => whole,
    }
}

/// Numbers nothing else has dealt with.
fn other_numbers(text: &str, lang: Lang) -> String {
    let times: Vec<_> = TIME.find_iter(text).map(|m| m.range()).collect();
    PLAIN_NUMBER
        .replace_all(text, |c: &Captures| {
            let Some(m) = c.get(0) else {
                return String::new();
            };
            let before = text[..m.start()].chars().next_back();
            let after = text[m.end()..].chars().next();
            // Part of a name ("MP3", "c3eb"), or of a time.
            let named =
                before.is_some_and(char::is_alphabetic) || after.is_some_and(char::is_alphabetic);
            if named || times.iter().any(|t| t.contains(&m.start())) {
                return m.as_str().to_string();
            }
            Amount::read(m.as_str(), lang).said(lang, false)
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polish() {
        for (written, said) in [
            (
                "Koszt to 1 250,50 zł, czyli około 15% budżetu.",
                "Koszt to tysiąc dwieście pięćdziesiąt złotych i 50 groszy, czyli około 15 procent budżetu.",
            ),
            (
                "Spotkanie jest o 14:30, w wersji 0.1.3 aplikacji.",
                "Spotkanie jest o 14:30, w wersji zero kropka jeden kropka trzy aplikacji.",
            ),
            (
                "Zapłacisz $20 albo 3 € miesięcznie.",
                "Zapłacisz 20 dolarów albo 3 euro miesięcznie.",
            ),
            (
                "To zajmie np. 5 min, tzn. do godz. 18:00.",
                "To zajmie na przykład 5 minut, to znaczy do godziny 18:00.",
            ),
            (
                "Plik README.md ma 120 KB & 3 sekcje.",
                "Plik README kropka md ma sto dwadzieścia kilobajtów i 3 sekcje.",
            ),
            (
                "Temperatura to -5°C, a prędkość 80 km/h.",
                "Temperatura to minus 5 stopni, a prędkość 80 kilometrów na godzinę.",
            ),
            (
                "Mam 25 zadań na 21 grudnia 2026 roku.",
                "Mam 25 zadań na dwudziestego pierwszego grudnia dwa tysiące dwudziestego szóstego roku.",
            ),
            (
                "Wydano 2026-12-21.",
                "Wydano dwudziestego pierwszego grudnia dwa tysiące dwudziestego szóstego roku.",
            ),
            (
                "PR #349 jest połączony.",
                "PR numer trzysta czterdzieści dziewięć jest połączony.",
            ),
            (
                "W 2025 r. było 12500 osób, wzrost o 3,5%.",
                "W 2025 roku było dwanaście tysięcy pięćset osób, wzrost o 3 przecinek 5 procent.",
            ),
            ("Trwa 5–10 minut itd.", "Trwa 5 do 10 minut i tak dalej."),
            ("Oto 2. punkt.", "Oto 2 punkt."),
            (
                "Zbiórka, MP3 i c3eb zostają.",
                "Zbiórka, MP3 i c3eb zostają.",
            ),
            ("Zostało 0,05 zł i 22 zł.", "Zostało 5 groszy i 22 złote."),
        ] {
            assert_eq!(prepare(written, Lang::Pl), said);
        }
    }

    #[test]
    fn other_languages() {
        for (lang, written, said) in [
            (
                Lang::En,
                "It costs $1,250.50, about 15% of the budget.",
                "It costs one thousand two hundred fifty dollars and 50 cents, about 15 percent of the budget.",
            ),
            (
                Lang::En,
                "In 2026 we had 1,250 users, e.g. on 2026-12-21.",
                "In 2026 we had one thousand two hundred fifty users, for example on December 21, 2026.",
            ),
            (
                Lang::De,
                "Das kostet 1.250,50 €, z. B. am 21.",
                "Das kostet eintausend zweihundertfünfzig Euro und 50 Cent, zum Beispiel am 21.",
            ),
            (
                Lang::Fr,
                "Environ 1 250 € ou 3,25 %",
                "Environ mille deux cent cinquante euros ou 3 virgule 25 pour cent",
            ),
            (Lang::Es, "Son 101 km", "Son ciento uno kilómetros"),
            (
                Lang::Sv,
                "Det tar 1 h, dvs. 60 min",
                "Det tar 1 timme, det vill säga 60 minuter",
            ),
            (
                Lang::Uk,
                "Це 1250 ₴ і 3%",
                "Це тисяча двісті п’ятдесят гривень і 3 відсотки",
            ),
            (
                Lang::Pt,
                "Custa R$ 1.250,00",
                "Custa mil duzentos e cinquenta reais",
            ),
        ] {
            assert_eq!(prepare(written, lang), said);
        }
    }

    #[test]
    fn odd_text_does_not_break_it() {
        for text in [
            "",
            "...",
            "1.2.3.4.5.6",
            "99999999999999999999 €",
            "0,",
            "-",
            "#",
            "$",
            "1,2,3",
            "007",
            "½ 3²",
        ] {
            for lang in Lang::ALL {
                prepare(text, lang);
            }
        }
    }
}
