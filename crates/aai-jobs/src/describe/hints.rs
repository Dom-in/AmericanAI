//! Plain words for each built-in job in the app's languages. The profiles'
//! own keywords are English and aimed at task texts; an owner describing a job
//! writes everyday words, in their own language. Same syntax as
//! [`crate::JobSpec::keywords`]: lower case, `*` matches any ending.

/// Extra words for a built-in profile; empty for any other.
pub(super) fn for_profile(id: &str) -> &'static [&'static str] {
    match id.strip_prefix(crate::builtin::BUILTIN_PREFIX) {
        Some("researcher") => RESEARCHER,
        Some("data_analyst") => DATA_ANALYST,
        Some("qa_tester") => QA_TESTER,
        Some("technical_writer") => WRITER,
        Some("software_engineer") => ENGINEER,
        Some("code_reviewer") => REVIEWER,
        Some("product_manager") => PRODUCT,
        Some("devops_engineer") => DEVOPS,
        Some("security_auditor") => SECURITY,
        Some("reverse_engineer") => REVERSE,
        _ => &[],
    }
}

#[rustfmt::skip]
const RESEARCHER: &[&str] = &[
    // en
    "news", "competitor*", "market research", "find information",
    // pl
    "badani*", "badać", "zbada*", "wyszuk*", "szuka*", "znajd*", "sprawdza*", "konkurenc*", "wiadomości", "informacj*", "porówn*",
    // sv
    "forsk*", "undersök*", "nyheter", "konkurrent*", "jämför*", "hitta information",
    // de
    "recherch*", "forsch*", "nachrichten", "konkurren*", "wettbewerb*", "vergleich*", "informationen",
    // es, pt-BR
    "investiga*", "busca*", "noticias", "notícias", "competidor*", "competencia", "concorrente*", "concorrência", "pesquis*", "información", "informações",
    // fr
    "cherch*", "actualités", "concurren*", "informations",
    // uk
    "дослід*", "шука*", "знайти", "новин*", "конкурент*", "порівн*", "інформац*",
];
#[rustfmt::skip]
const DATA_ANALYST: &[&str] = &[
    "excel", "numbers", "sales figures", "chart*",
    "analiz*", "danych", "dane", "arkusz*", "wykres*", "statystyk*",
    "kalkylblad*", "diagram*", "siffror",
    "daten", "datenanalyse", "tabelle*", "statistik*", "zahlen", "auswert*",
    "datos", "dados", "planilha*", "hoja de cálculo", "estadístic*", "estatístic*", "gráfic*",
    "données", "tableur*", "statistique*", "graphique*",
    "аналіз*", "даних", "дані", "таблиц*", "статистик*", "графік*",
];
#[rustfmt::skip]
const QA_TESTER: &[&str] = &[
    "testow*", "testuj*", "błęd*",
    "testa", "testar", "buggar",
    "testen", "testet", "fehler",
    "probar", "errores", "erros",
    "tester", "bogues",
    "тестув*", "помилк*",
];
#[rustfmt::skip]
const WRITER: &[&str] = &[
    "blog*", "article*", "newsletter*", "write texts", "copywrit*", "proofread*",
    "pisa*", "pisz*", "napis*", "artykuł*", "tekst*", "dokumentacj*", "instrukcj*",
    "skriv*", "artiklar", "texter", "dokumentation*",
    "schreib*", "artikel", "texte", "anleitung*",
    "escrib*", "escrev*", "artículo*", "artigo*", "textos", "documentación", "documentação",
    "écri*", "rédig*", "textes",
    "писати", "пише", "напис*", "статт*", "текст*", "документац*", "інструкц*",
];
#[rustfmt::skip]
const ENGINEER: &[&str] = &[
    "website*", "web site*", "web app*", "mobile app*", "programmer*", "script*",
    "program*", "kod", "kodu", "stron* internetow*", "aplikacj*", "napraw*",
    "programmer*", "webbplats*", "kodar",
    "programmier*", "webseite*", "anwendung*",
    "código", "sitio web", "página web", "aplicación", "aplicativo*",
    "développ*", "site web",
    "програм*", "код", "сайт*", "застосун*",
];
#[rustfmt::skip]
const REVIEWER: &[&str] = &[
    "review code", "check pull requests",
    "przegląd* kodu", "sprawdza* kod*",
    "granska kod*", "kodgranskning*",
    "code prüfen", "codeprüfung*",
    "revisar código", "revisar el código", "revisar o código", "revisión de código", "revisão de código",
    "relire le code", "revue de code",
    "перевір* код*", "огляд коду",
];
#[rustfmt::skip]
const PRODUCT: &[&str] = &[
    "plan features", "planowa* produkt*", "wymagani*", "priorytet*",
    "produktplan*", "kravspec*",
    "produktplanung*", "anforderung*",
    "requisito*", "producto", "produto",
    "exigences", "cahier des charges",
    "вимог*", "продукт*", "пріоритет*",
];
#[rustfmt::skip]
const DEVOPS: &[&str] = &[
    "server*", "hosting", "backup*",
    "serwer*", "wdroż*", "wdraż*", "kopi* zapasow*",
    "driftsätt*", "säkerhetskopi*",
    "bereitstell*", "sicherungskopie*",
    "servidor*", "despliegue*", "implantação", "copias de seguridad",
    "serveur*", "déploie*", "déploy*", "sauvegarde*",
    "сервер*", "розгорт*", "резервн*",
];
// Both need the owner's authorisation, so a single word is not enough to
// suggest them (see `closest_profile`): phrases only.
#[rustfmt::skip]
const SECURITY: &[&str] = &[
    "audyt* bezpieczeństw*", "testy bezpieczeństw*", "säkerhetsgranskning* kod*",
    "sicherheit* prüf*", "auditoría de seguridad", "auditoria de segurança",
    "audit de sécurité", "аудит безпек*",
];
#[rustfmt::skip]
const REVERSE: &[&str] = &[
    "inżynieri* wsteczn*", "ingeniería inversa", "engenharia reversa",
    "ingénierie inverse", "rétro ingénierie", "зворотн* інженер*",
];
