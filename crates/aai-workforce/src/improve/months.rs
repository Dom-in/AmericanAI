//! Names of the months in the app's languages, as they are written in titles.
//! A few are ordinary words as well ("may", "march"); leaving those out of a
//! title only makes two titles more alike, never different.

const MONTHS: &[&str] = &[
    // en
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "jan",
    "feb",
    "apr",
    "jun",
    "jul",
    "aug",
    "sep",
    "sept",
    "oct",
    "nov",
    "dec",
    // pl
    "styczeń",
    "stycznia",
    "styczniu",
    "luty",
    "lutego",
    "lutym",
    "marzec",
    "marca",
    "marcu",
    "kwiecień",
    "kwietnia",
    "kwietniu",
    "maj",
    "maja",
    "maju",
    "czerwiec",
    "czerwca",
    "czerwcu",
    "lipiec",
    "lipca",
    "lipcu",
    "sierpień",
    "sierpnia",
    "sierpniu",
    "wrzesień",
    "września",
    "wrześniu",
    "październik",
    "października",
    "październiku",
    "listopad",
    "listopada",
    "listopadzie",
    "grudzień",
    "grudnia",
    "grudniu",
    // sv
    "januari",
    "februari",
    "mars",
    "juni",
    "juli",
    "augusti",
    "oktober",
    // de
    "januar",
    "jänner",
    "februar",
    "märz",
    "mai",
    "dezember",
    // es
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "setiembre",
    "octubre",
    "noviembre",
    "diciembre",
    // fr
    "janvier",
    "février",
    "avril",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
    // uk
    "січень",
    "січня",
    "січні",
    "лютий",
    "лютого",
    "лютому",
    "березень",
    "березня",
    "березні",
    "квітень",
    "квітня",
    "квітні",
    "травень",
    "травня",
    "травні",
    "червень",
    "червня",
    "червні",
    "липень",
    "липня",
    "липні",
    "серпень",
    "серпня",
    "серпні",
    "вересень",
    "вересня",
    "вересні",
    "жовтень",
    "жовтня",
    "жовтні",
    "листопад",
    "листопада",
    "листопаді",
    "грудень",
    "грудня",
    "грудні",
    // pt
    "janeiro",
    "fevereiro",
    "março",
    "maio",
    "junho",
    "julho",
    "setembro",
    "outubro",
    "novembro",
    "dezembro",
];

/// Whether a lower-case word is the name of a month.
pub(super) fn is_month(word: &str) -> bool {
    MONTHS.contains(&word)
}

/// Small words written before a date: "for March", "za marzec", "für März".
const BEFORE_DATES: &[&str] = &[
    "for", "in", "of", "on", "from", "by", "the", // en
    "za", "z", "ze", "w", "we", "na", "od", "do", // pl
    "för", "i", "från", "den", // sv
    "für", "im", "vom", "von", "am", "zum", "bis", // de
    "de", "del", "en", "para", // es
    "du", "pour", "le", // fr
    "за", "з", "із", "в", "у", "від", "до", "на", // uk
    "em", "do", "no", // pt-BR
];

/// Whether a lower-case word at the end of a title only led to its date.
pub(super) fn leads_to_date(word: &str) -> bool {
    BEFORE_DATES.contains(&word)
}
