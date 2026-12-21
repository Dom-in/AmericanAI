//! Which language an answer is written in, so that it is read with the right voice.

use whatlang::{Detector, Lang};

/// Shorter text is too little to tell all languages apart.
const ENOUGH: usize = 40;

/// The language of `text` as a tag such as "pl". `likely` is the language the
/// owner uses the app in; short text is taken for that or for English.
pub fn detect(text: &str, likely: &str) -> String {
    let likely = likely.split(['-', '_']).next().unwrap_or("en");
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    if letters >= ENOUGH
        && let Some(info) = whatlang::detect(text)
        && (info.is_reliable() || info.confidence() > 0.3)
        && let Some(tag) = tag(info.lang())
    {
        return tag.into();
    }
    let Some(expected) = lang(likely) else {
        return likely.into();
    };
    if expected == Lang::Eng {
        return "en".into();
    }
    let found = Detector::with_allowlist(vec![expected, Lang::Eng]).detect(text);
    match found {
        Some(info) if info.lang() == Lang::Eng && info.confidence() > 0.2 => "en".into(),
        _ => likely.into(),
    }
}

const TAGS: &[(Lang, &str)] = &[
    (Lang::Eng, "en"),
    (Lang::Pol, "pl"),
    (Lang::Swe, "sv"),
    (Lang::Deu, "de"),
    (Lang::Spa, "es"),
    (Lang::Fra, "fr"),
    (Lang::Ukr, "uk"),
    (Lang::Por, "pt"),
    (Lang::Ita, "it"),
    (Lang::Nld, "nl"),
    (Lang::Ces, "cs"),
    (Lang::Slk, "sk"),
    (Lang::Ron, "ro"),
    (Lang::Hun, "hu"),
    (Lang::Bul, "bg"),
    (Lang::Hrv, "hr"),
    (Lang::Dan, "da"),
    (Lang::Nob, "nb"),
    (Lang::Fin, "fi"),
    (Lang::Ell, "el"),
    (Lang::Tur, "tr"),
    (Lang::Ara, "ar"),
    (Lang::Heb, "he"),
    (Lang::Hin, "hi"),
    (Lang::Jpn, "ja"),
    (Lang::Kor, "ko"),
    (Lang::Cmn, "zh"),
    (Lang::Lit, "lt"),
    (Lang::Lav, "lv"),
    (Lang::Est, "et"),
    (Lang::Slv, "sl"),
    (Lang::Vie, "vi"),
    (Lang::Ind, "id"),
    (Lang::Rus, "ru"),
];

fn tag(lang: Lang) -> Option<&'static str> {
    TAGS.iter().find(|(l, _)| *l == lang).map(|(_, t)| *t)
}

fn lang(tag: &str) -> Option<Lang> {
    TAGS.iter().find(|(_, t)| *t == tag).map(|(l, _)| *l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_told_apart() {
        for (text, likely, wanted) in [
            (
                "Plan na piątek jest gotowy. Sprawdź go i powiedz, co zmienić.",
                "en",
                "pl",
            ),
            (
                "The plan for Friday is ready. Have a look and tell me what to change.",
                "pl",
                "en",
            ),
            ("Gotowe.", "pl", "pl"),
            ("Jasne, robię to teraz.", "pl", "pl"),
            ("Done. I changed the three files.", "pl", "en"),
            (
                "Der Plan für Freitag ist fertig, bitte sehen Sie ihn sich an.",
                "pl",
                "de",
            ),
            (
                "План на п’ятницю готовий, подивися і скажи, що змінити.",
                "pl",
                "uk",
            ),
            ("Ok", "sv", "sv"),
            ("", "pt-BR", "pt"),
        ] {
            assert_eq!(detect(text, likely), wanted, "{text}");
        }
    }
}
