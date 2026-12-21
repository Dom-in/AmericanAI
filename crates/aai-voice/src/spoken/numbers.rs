//! Whole numbers in words, in the app's languages. The speech model reads
//! small numbers well and larger ones wrongly ("1250" became "90"), so those
//! are written out before it sees them.

use super::Lang;

/// Above this the digits are read one by one.
pub const LARGEST: u64 = 999_999_999_999;

/// Which form of a noun follows a number in Polish and Ukrainian: 1, 2 to 4, 5 and more.
pub fn slavic_form(n: u64) -> usize {
    match (n, n % 10, n % 100) {
        (1, ..) => 0,
        (_, 2..=4, r) if !(12..=14).contains(&r) => 1,
        _ => 2,
    }
}

/// Like [`slavic_form`], but Ukrainian also says 21, 31, ... with the first form.
pub fn form(n: u64, lang: Lang) -> usize {
    match lang {
        Lang::Pl => slavic_form(n),
        Lang::Uk if n % 10 == 1 && n % 100 != 11 => 0,
        Lang::Uk => slavic_form(n),
        _ => usize::from(n != 1),
    }
}

fn list(words: &'static str, i: u64) -> &'static str {
    words.split(' ').nth(i as usize).unwrap_or_default()
}

pub fn words(n: u64, lang: Lang) -> String {
    if n == 0 {
        return match lang {
            Lang::En => "zero",
            Lang::Pl => "zero",
            Lang::Sv => "noll",
            Lang::De => "null",
            Lang::Es => "cero",
            Lang::Fr => "zéro",
            Lang::Uk => "нуль",
            Lang::Pt => "zero",
        }
        .into();
    }
    let mut parts: Vec<String> = Vec::new();
    for power in [3_u32, 2, 1] {
        let unit = 1000_u64.pow(power);
        let count = n / unit % 1000;
        // "mil millones": Spanish has no word of its own for a thousand million.
        let count = match (lang, power) {
            (Lang::Es, 3) => 0,
            (Lang::Es, 2) => n / unit % 1_000_000,
            _ => count,
        };
        if count > 0 {
            parts.push(thousands(count, power, lang));
        }
    }
    let rest = n % 1000;
    if rest > 0 {
        let joined =
            lang == Lang::Pt && !parts.is_empty() && (rest < 100 || rest.is_multiple_of(100));
        let rest = below_thousand(rest, lang);
        parts.push(if joined { format!("e {rest}") } else { rest });
    }
    parts.join(" ")
}

/// `count` thousands, millions or thousand millions.
fn thousands(count: u64, power: u32, lang: Lang) -> String {
    let names: [&str; 3] = match (lang, power) {
        (Lang::En, 1) => ["thousand"; 3],
        (Lang::En, 2) => ["million"; 3],
        (Lang::En, _) => ["billion"; 3],
        (Lang::Pl, 1) => ["tysiąc", "tysiące", "tysięcy"],
        (Lang::Pl, 2) => ["milion", "miliony", "milionów"],
        (Lang::Pl, _) => ["miliard", "miliardy", "miliardów"],
        (Lang::Sv, 1) => ["tusen"; 3],
        (Lang::Sv, 2) => ["miljon", "miljoner", "miljoner"],
        (Lang::Sv, _) => ["miljard", "miljarder", "miljarder"],
        (Lang::De, 1) => ["tausend"; 3],
        (Lang::De, 2) => ["Million", "Millionen", "Millionen"],
        (Lang::De, _) => ["Milliarde", "Milliarden", "Milliarden"],
        (Lang::Es, 1) => ["mil"; 3],
        (Lang::Es, _) => ["millón", "millones", "millones"],
        (Lang::Fr, 1) => ["mille"; 3],
        (Lang::Fr, 2) => ["million", "millions", "millions"],
        (Lang::Fr, _) => ["milliard", "milliards", "milliards"],
        (Lang::Uk, 1) => ["тисяча", "тисячі", "тисяч"],
        (Lang::Uk, 2) => ["мільйон", "мільйони", "мільйонів"],
        (Lang::Uk, _) => ["мільярд", "мільярди", "мільярдів"],
        (Lang::Pt, 1) => ["mil"; 3],
        (Lang::Pt, 2) => ["milhão", "milhões", "milhões"],
        (Lang::Pt, _) => ["bilhão", "bilhões", "bilhões"],
    };
    let name = names[form(count, lang)];
    let number = match (lang, power, count) {
        // Said without a "one" in front.
        (Lang::Pl | Lang::Uk, _, 1) | (Lang::Es | Lang::Fr | Lang::Pt, 1, 1) => return name.into(),
        (Lang::Sv, 1, 1) => return "ettusen".into(),
        (Lang::Sv, _, 1) => "en".into(),
        (Lang::De, 1, 1) => return "eintausend".into(),
        (Lang::De, _, 1) => "eine".into(),
        (Lang::Es, _, 1) => "un".into(),
        (Lang::Es, _, n) if n >= 1000 => words(n, lang),
        // "ochenta y un mil", "veintiún mil"
        (Lang::Es, _, n) => below_thousand(n, lang).strip_suffix("uno").map_or_else(
            || below_thousand(n, lang),
            |s| {
                if s == "veinti" {
                    "veintiún".into()
                } else {
                    format!("{s}un")
                }
            },
        ),
        // "дві тисячі", "двадцять одна тисяча": thousands are feminine.
        (Lang::Uk, 1, n) => {
            let w = below_thousand(n, lang);
            if let Some(s) = w.strip_suffix("один") {
                format!("{s}одна")
            } else if let Some(s) = w.strip_suffix("два") {
                format!("{s}дві")
            } else {
                w
            }
        }
        // "deux cent mille", without the s.
        (Lang::Fr, 1, n) => {
            let mut w = below_thousand(n, lang);
            if w.ends_with("cents") || w.ends_with("vingts") {
                w.pop();
            }
            w
        }
        (_, _, n) => below_thousand(n, lang),
    };
    let space = if lang == Lang::De && power == 1 {
        ""
    } else {
        " "
    };
    format!("{number}{space}{name}")
}

fn below_thousand(n: u64, lang: Lang) -> String {
    let (hundreds, rest) = (n / 100, n % 100);
    let low = if rest > 0 {
        below_hundred(rest, lang)
    } else {
        String::new()
    };
    if hundreds == 0 {
        return low;
    }
    let high = match lang {
        Lang::En => format!("{} hundred", below_hundred(hundreds, lang)),
        Lang::Pl => list("_ sto dwieście trzysta czterysta pięćset sześćset siedemset osiemset dziewięćset", hundreds).into(),
        Lang::Uk => list("_ сто двісті триста чотириста п’ятсот шістсот сімсот вісімсот дев’ятсот", hundreds).into(),
        Lang::Sv => format!("{}hundra", below_hundred(hundreds, lang)),
        Lang::De => format!("{}hundert", if hundreds == 1 { "ein".into() } else { below_hundred(hundreds, lang) }),
        Lang::Es if n == 100 => "cien".into(),
        Lang::Es => list("_ ciento doscientos trescientos cuatrocientos quinientos seiscientos setecientos ochocientos novecientos", hundreds).into(),
        Lang::Fr => match (hundreds, rest) {
            (1, _) => "cent".into(),
            (_, 0) => format!("{} cents", below_hundred(hundreds, lang)),
            _ => format!("{} cent", below_hundred(hundreds, lang)),
        },
        Lang::Pt if n == 100 => "cem".into(),
        Lang::Pt => list("_ cento duzentos trezentos quatrocentos quinhentos seiscentos setecentos oitocentos novecentos", hundreds).into(),
    };
    match (lang, low.is_empty()) {
        (_, true) => high,
        (Lang::Sv | Lang::De, _) => high + &low,
        (Lang::Pt, _) => format!("{high} e {low}"),
        _ => format!("{high} {low}"),
    }
}

fn below_hundred(n: u64, lang: Lang) -> String {
    let (small, tens) = match lang {
        Lang::En => (
            "_ one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen",
            "_ _ twenty thirty forty fifty sixty seventy eighty ninety",
        ),
        Lang::Pl => (
            "_ jeden dwa trzy cztery pięć sześć siedem osiem dziewięć dziesięć jedenaście dwanaście trzynaście czternaście piętnaście szesnaście siedemnaście osiemnaście dziewiętnaście",
            "_ _ dwadzieścia trzydzieści czterdzieści pięćdziesiąt sześćdziesiąt siedemdziesiąt osiemdziesiąt dziewięćdziesiąt",
        ),
        Lang::Uk => (
            "_ один два три чотири п’ять шість сім вісім дев’ять десять одинадцять дванадцять тринадцять чотирнадцять п’ятнадцять шістнадцять сімнадцять вісімнадцять дев’ятнадцять",
            "_ _ двадцять тридцять сорок п’ятдесят шістдесят сімдесят вісімдесят дев’яносто",
        ),
        Lang::Sv => (
            "_ ett två tre fyra fem sex sju åtta nio tio elva tolv tretton fjorton femton sexton sjutton arton nitton",
            "_ _ tjugo trettio fyrtio femtio sextio sjuttio åttio nittio",
        ),
        Lang::De => (
            "_ eins zwei drei vier fünf sechs sieben acht neun zehn elf zwölf dreizehn vierzehn fünfzehn sechzehn siebzehn achtzehn neunzehn",
            "_ _ zwanzig dreißig vierzig fünfzig sechzig siebzig achtzig neunzig",
        ),
        Lang::Es => (
            "_ uno dos tres cuatro cinco seis siete ocho nueve diez once doce trece catorce quince dieciséis diecisiete dieciocho diecinueve veinte veintiuno veintidós veintitrés veinticuatro veinticinco veintiséis veintisiete veintiocho veintinueve",
            "_ _ _ treinta cuarenta cincuenta sesenta setenta ochenta noventa",
        ),
        Lang::Fr => (
            "_ un deux trois quatre cinq six sept huit neuf dix onze douze treize quatorze quinze seize dix-sept dix-huit dix-neuf",
            "_ _ vingt trente quarante cinquante soixante soixante quatre-vingt quatre-vingt",
        ),
        Lang::Pt => (
            "_ um dois três quatro cinco seis sete oito nove dez onze doze treze quatorze quinze dezesseis dezessete dezoito dezenove",
            "_ _ vinte trinta quarenta cinquenta sessenta setenta oitenta noventa",
        ),
    };
    if n < 20 || (lang == Lang::Es && n < 30) {
        return list(small, n).into();
    }
    let ten = list(tens, n / 10);
    if lang == Lang::Fr {
        // 70 to 79 and 90 to 99 count on from 60 and 80.
        let rest = if matches!(n / 10, 7 | 9) {
            n % 10 + 10
        } else {
            n % 10
        };
        return match (n, rest) {
            (80, _) => "quatre-vingts".into(),
            (_, 0) => ten.into(),
            (21..=71, 1 | 11) => format!("{ten} et {}", list(small, rest)),
            _ => format!("{ten}-{}", list(small, rest)),
        };
    }
    let one = n % 10;
    if one == 0 {
        return ten.into();
    }
    let low = list(small, one);
    match lang {
        Lang::En => format!("{ten}-{low}"),
        Lang::Sv => format!("{ten}{low}"),
        Lang::De => format!("{}und{ten}", if one == 1 { "ein" } else { low }),
        Lang::Es => format!("{ten} y {low}"),
        Lang::Pt => format!("{ten} e {low}"),
        _ => format!("{ten} {low}"),
    }
}

/// "dwudziestego pierwszego", "dwa tysiące dwudziestego szóstego": days and years in Polish dates.
pub fn polish_of(n: u64) -> Option<String> {
    let small = "_ pierwszego drugiego trzeciego czwartego piątego szóstego siódmego ósmego dziewiątego dziesiątego jedenastego dwunastego trzynastego czternastego piętnastego szesnastego siedemnastego osiemnastego dziewiętnastego";
    let tens = "_ _ dwudziestego trzydziestego czterdziestego pięćdziesiątego sześćdziesiątego siedemdziesiątego osiemdziesiątego dziewięćdziesiątego";
    let rest = n % 100;
    if rest == 0 || n > 2999 {
        return None;
    }
    let last = match (rest / 10, rest % 10) {
        (0 | 1, _) => list(small, rest).to_string(),
        (t, 0) => list(tens, t).to_string(),
        (t, o) => format!("{} {}", list(tens, t), list(small, o)),
    };
    Some(if n < 100 {
        last
    } else {
        format!("{} {last}", words(n - rest, Lang::Pl))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_every_language() {
        for (lang, n, said) in [
            (Lang::En, 1250, "one thousand two hundred fifty"),
            (Lang::En, 1_000_021, "one million twenty-one"),
            (Lang::Pl, 1250, "tysiąc dwieście pięćdziesiąt"),
            (Lang::Pl, 12_500, "dwanaście tysięcy pięćset"),
            (Lang::Pl, 22_114, "dwadzieścia dwa tysiące sto czternaście"),
            (Lang::Pl, 5_000_003, "pięć milionów trzy"),
            (Lang::Sv, 1121, "ettusen etthundratjugoett"),
            (Lang::Sv, 2_000_000, "två miljoner"),
            (Lang::De, 1121, "eintausend einhunderteinundzwanzig"),
            (Lang::De, 3_000_100, "drei Millionen einhundert"),
            (Lang::Es, 1121, "mil ciento veintiuno"),
            (Lang::Es, 21_031, "veintiún mil treinta y uno"),
            (Lang::Es, 2_000_000_100, "dos mil millones cien"),
            (Lang::Fr, 1250, "mille deux cent cinquante"),
            (Lang::Fr, 271, "deux cent soixante et onze"),
            (Lang::Fr, 200_080, "deux cent mille quatre-vingts"),
            (
                Lang::Fr,
                1_300_195,
                "un million trois cent mille cent quatre-vingt-quinze",
            ),
            (Lang::Uk, 2021, "дві тисячі двадцять один"),
            (Lang::Uk, 21_000, "двадцять одна тисяча"),
            (Lang::Uk, 12_345, "дванадцять тисяч триста сорок п’ять"),
            (Lang::Pt, 1121, "mil cento e vinte e um"),
            (Lang::Pt, 2100, "dois mil e cem"),
            (Lang::Pt, 1_000_005, "um milhão e cinco"),
        ] {
            assert_eq!(words(n, lang), said);
        }
        assert_eq!(polish_of(21).as_deref(), Some("dwudziestego pierwszego"));
        assert_eq!(
            polish_of(2026).as_deref(),
            Some("dwa tysiące dwudziestego szóstego")
        );
    }

    /// Every number up to a thousand has words, and no two sound the same.
    #[test]
    fn nothing_is_missing() {
        for lang in Lang::ALL {
            let mut seen = std::collections::HashSet::new();
            for n in (0..=1000).chain([10_000, 999_999, LARGEST]) {
                let said = words(n, lang);
                assert!(
                    !said.contains('_') && !said.contains("  ") && said == said.trim(),
                    "{lang:?} {n}: {said:?}"
                );
                assert!(seen.insert(said), "{lang:?} {n}");
            }
        }
    }
}
