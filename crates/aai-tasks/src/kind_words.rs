//! What kind of work a task is, suggested by fixed rules from the words of
//! its title, or else of the job title of who does it. No model is asked. It
//! is a suggestion: the owner sees it and can choose another kind.
//!
//! The words are those of the app's eight languages. A title that matches
//! nothing gets no suggestion, so work is never put in a kind by guessing.

use crate::model::TaskCategory;
use serde::{Deserialize, Serialize};

/// What the suggestion is based on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KindFrom {
    Title,
    Job,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindSuggestion {
    pub category: TaskCategory,
    pub from: KindFrom,
}

/// Rules in order: the first kind with a matching word wins, so the more
/// telling words come first ("Fix the test" is a bug, "Write tests" testing).
/// A word ending in `*` matches every word that starts with it.
type Rules = &'static [(TaskCategory, &'static [&'static str])];

const TITLE: Rules = &[
    (
        TaskCategory::Bug,
        &[
            "bug",
            "bugs",
            "bugfix*",
            "fix",
            "fixes",
            "fixing",
            "crash*",
            "broken", //
            "błąd",
            "błęd*",
            "napraw*",
            "awari*",
            "åtgärda",
            "bugg*",
            "krasch*",
            "fehler*",
            "behebe*",
            "beheben",
            "reparier*",
            "absturz*",
            "errores",
            "corrig*",
            "arregl*",
            "bogue*",
            "réparer",
            "répare",
            "помилк*",
            "виправ*",
            "полагод*",
            "conserte*",
            "consertar",
        ],
    ),
    (
        TaskCategory::Testing,
        &[
            "test",
            "tests",
            "testing",
            "qa", //
            "testy",
            "testów",
            "przetestuj*",
            "przetestow*",
            "testa",
            "tester",
            "testen",
            "teste",
            "testes",
            "testar",
            "prueba",
            "pruebas",
            "probar",
            "тест*",
            "протестуй*",
            "протестув*",
        ],
    ),
    (
        TaskCategory::Documentation,
        &[
            "documentation",
            "docs",
            "readme",
            "changelog", //
            "dokumentacj*",
            "instrukcj*",
            "dokumentation*",
            "handbuch",
            "anleitung*",
            "handbok",
            "documentación",
            "documentação",
            "manuel",
            "документац*",
            "інструкц*",
        ],
    ),
    (
        TaskCategory::Design,
        &[
            "design*",
            "redesign*",
            "logo",
            "logos",
            "mockup*",
            "wireframe*",
            "banner*",
            "poster*",
            "illustration*", //
            "projekt graficzny",
            "grafik*",
            "plakat*",
            "ilustracj*",
            "layout*",
            "entwirf",
            "diseñ*",
            "cartel*",
            "maquette*",
            "affiche*",
            "дизайн*",
            "логотип*",
            "плакат*",
            "ilustra*",
        ],
    ),
    (
        TaskCategory::Communication,
        &[
            "email*",
            "emails",
            "mail",
            "mails",
            "reply",
            "respond",
            "answer",
            "customer support",
            "outreach",
            "invite*", //
            "odpowiedz",
            "odpisz",
            "wiadomoś*",
            "mejl*",
            "maila",
            "svara",
            "mejla",
            "antworte*",
            "beantworte*",
            "correo*",
            "responde*",
            "responder",
            "répondre",
            "réponds",
            "courriel*",
            "лист",
            "листи",
            "листа",
            "відповід*",
            "відповісти",
            "повідом*",
        ],
    ),
    (
        TaskCategory::Analysis,
        &[
            "report",
            "reports",
            "analyse*",
            "analyze*",
            "analysis",
            "statistics",
            "forecast*",
            "spreadsheet*", //
            "raport*",
            "analiz*",
            "przeanalizuj",
            "zestawieni*",
            "statystyk*",
            "rapport*",
            "analysera",
            "statistik*",
            "bericht*",
            "auswert*",
            "informe*",
            "análisis",
            "analiza*",
            "analyser",
            "звіт*",
            "аналіз*",
            "проаналізу*",
            "relatório*",
            "análise*",
            "analis*",
        ],
    ),
    (
        TaskCategory::Research,
        &[
            "research*",
            "investigate",
            "investigation",
            "compare",
            "comparison",
            "competitor*",
            "survey", //
            "zbadaj*",
            "badani*",
            "porówn*",
            "konkurencj*",
            "undersök*",
            "jämför*",
            "konkurrent*",
            "recherch*",
            "vergleich*",
            "untersuch*",
            "konkurrenz*",
            "investig*",
            "compara*",
            "competidor*",
            "competencia",
            "enquêt*",
            "concurrents",
            "concurrence",
            "concurrentiel*",
            "дослід*",
            "порівня*",
            "конкурент*",
            "pesquis*",
            "concorr*",
        ],
    ),
    (
        TaskCategory::Writing,
        &[
            "write",
            "rewrite",
            "draft",
            "article*",
            "blog*",
            "newsletter*",
            "post",
            "posts",
            "proofread*",
            "translate*",
            "translation*",
            "copywriting", //
            "napisz",
            "napisać",
            "artykuł*",
            "wpis*",
            "tekst*",
            "przetłumacz*",
            "tłumacz*",
            "skriv*",
            "artikel*",
            "artiklar",
            "inlägg*",
            "översätt*",
            "schreib*",
            "beitrag*",
            "beiträge",
            "übersetz*",
            "text",
            "texte",
            "texto*",
            "escrib*",
            "artículo*",
            "traduc*",
            "traduz*",
            "traduir*",
            "écri*",
            "rédig*",
            "напис*",
            "напиш*",
            "статт*",
            "допис*",
            "переклад*",
            "перекла*",
            "escrev*",
            "artigo*",
        ],
    ),
    (
        TaskCategory::Release,
        &[
            "release",
            "releases", //
            "wydani*",
            "wydaj",
            "släpp",
            "veröffentlich*",
            "lanzamiento*",
            "publication",
            "випуск*",
            "випусти*",
            "lançamento*",
            "lançar",
        ],
    ),
    (
        TaskCategory::Infrastructure,
        &[
            "deploy*",
            "server*",
            "backup*",
            "hosting",
            "docker*",
            "database*",
            "pipeline*", //
            "wdroż*",
            "serwer*",
            "kopia zapasowa",
            "baza danych",
            "driftsätt*",
            "säkerhetskopi*",
            "databas*",
            "bereitstell*",
            "datenbank*",
            "sicherungskopie*",
            "servidor*",
            "desplieg*",
            "déploie*",
            "déploy*",
            "serveur*",
            "сервер*",
            "розгорн*",
            "implant*",
        ],
    ),
    (
        TaskCategory::TechDebt,
        &[
            "refactor*",
            "cleanup",
            "tech debt", //
            "refaktor*",
            "refactoris*",
            "рефактор*",
            "refator*",
        ],
    ),
    (
        TaskCategory::Improvement,
        &[
            "improve*",
            "optimise*",
            "optimize*",
            "faster",
            "upgrade*", //
            "ulepsz*",
            "popraw*",
            "przyspiesz*",
            "usprawni*",
            "förbättra*",
            "optimera*",
            "verbesser*",
            "optimier*",
            "mejora*",
            "optimiza*",
            "amélior*",
            "optimis*",
            "покращ*",
            "поліпш*",
            "оптиміз*",
            "melhor*",
            "otimiz*",
        ],
    ),
    (
        TaskCategory::Feature,
        &[
            "feature*",
            "implement*", //
            "funkcj*",
            "zaimplementuj*",
            "funktion*",
            "implementier*",
            "funcionalidad*",
            "fonctionnalité*",
            "implément*",
            "функці*",
            "реаліз*",
            "впровад*",
        ],
    ),
];

const JOB: Rules = &[
    (
        TaskCategory::Testing,
        &[
            "tester*",
            "qa",
            "quality",
            "jakości",
            "testare",
            "testar*",
            "testeur*",
            "qualitätssicherung",
            "calidad",
            "qualité",
            "qualidade",
            "тестувальни*",
        ],
    ),
    (
        TaskCategory::Design,
        &[
            "design*",
            "illustrator*",
            "grafi*",
            "projektant*",
            "diseñador*",
            "graphiste*",
            "дизайн*",
            "графі*",
        ],
    ),
    (
        TaskCategory::Communication,
        &[
            "support",
            "helpdesk",
            "receptionist*",
            "community", //
            "obsług*",
            "wsparci*",
            "kundtjänst*",
            "kundenservice",
            "kundendienst",
            "atención",
            "soporte",
            "assistance",
            "підтрим*",
            "atendimento",
            "suporte",
        ],
    ),
    (
        TaskCategory::Analysis,
        &[
            "analyst*",
            "analityk*",
            "analityczk*",
            "analytiker*",
            "analista*",
            "analyste*",
            "аналіти*",
            "accountant*",
            "księgow*",
            "controller*",
        ],
    ),
    (
        TaskCategory::Research,
        &[
            "research*",
            "badacz*",
            "forskare",
            "forscher*",
            "investigador*",
            "chercheu*",
            "дослідни*",
            "pesquisador*",
        ],
    ),
    (
        TaskCategory::Writing,
        &[
            "writer*",
            "copywriter*",
            "editor*",
            "journalist*",
            "translator*",
            "author*", //
            "redaktor*",
            "tłumacz*",
            "autor*",
            "skribent*",
            "redaktör*",
            "översättare",
            "texter*",
            "redakteur*",
            "übersetzer*",
            "redactor*",
            "escritor*",
            "traductor*",
            "periodista*",
            "rédact*",
            "traduct*",
            "редактор*",
            "письменни*",
            "перекладач*",
            "копірайтер*",
            "redator*",
            "tradutor*",
        ],
    ),
    (
        TaskCategory::Infrastructure,
        &["devops", "sysadmin*", "sre"],
    ),
];

fn matches(rule: &str, words: &[String], joined: &str) -> bool {
    if rule.contains(' ') {
        return joined.contains(&format!(" {rule} "));
    }
    match rule.strip_suffix('*') {
        Some(stem) => words.iter().any(|w| w.starts_with(stem)),
        None => words.iter().any(|w| w == rule),
    }
}

fn by_rules(rules: Rules, text: &str) -> Option<TaskCategory> {
    let words: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let joined = format!(" {} ", words.join(" "));
    rules
        .iter()
        .find(|(_, list)| list.iter().any(|r| matches(r, &words, &joined)))
        .map(|(kind, _)| *kind)
}

/// The kind of work a title, or else a job title, speaks of.
pub fn suggest_kind(title: &str, job: Option<&str>) -> Option<KindSuggestion> {
    let from = |category, from| KindSuggestion { category, from };
    by_rules(TITLE, title)
        .map(|c| from(c, KindFrom::Title))
        .or_else(|| by_rules(JOB, job?).map(|c| from(c, KindFrom::Job)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(t: &str) -> Option<TaskCategory> {
        suggest_kind(t, None).map(|s| s.category)
    }

    #[test]
    fn titles_in_every_language_get_their_kind() {
        use TaskCategory::*;
        for (text, kind) in [
            ("Fix the login page", Bug),
            ("Napraw formularz kontaktowy", Bug),
            ("Do the usual", Other),
            ("Write tests for the parser", Testing),
            ("Write a blog post about spring", Writing),
            ("Napisz artykuł na stronę", Writing),
            ("Skriv ett inlägg", Writing),
            ("Schreibe einen Beitrag", Writing),
            ("Escribir un artículo", Writing),
            ("Rédiger la page d'accueil", Writing),
            ("Напиши статтю", Writing),
            ("Escrever um artigo", Writing),
            ("Weekly sales report", Analysis),
            ("Raport sprzedaży", Analysis),
            ("Compare our competitors", Research),
            ("Zaprojektuj logo", Design),
            ("Reply to the customers", Communication),
            ("Refactor the parser", TechDebt),
            ("Improve the start page", Improvement),
            ("Deploy the site", Infrastructure),
        ] {
            assert_eq!(title(text).unwrap_or(Other), kind, "{text}");
        }
    }

    #[test]
    fn a_word_inside_another_word_does_not_count_and_no_match_says_nothing() {
        for text in [
            "Prefix the names",
            "Contest rules",
            "Do the thing",
            "",
            "123",
        ] {
            assert_eq!(title(text), None, "{text}");
        }
    }

    #[test]
    fn the_job_is_used_only_when_the_title_says_nothing() {
        let s = suggest_kind("Monday", Some("Senior Copywriter")).unwrap();
        assert_eq!((s.category, s.from), (TaskCategory::Writing, KindFrom::Job));
        let s = suggest_kind("Fix the footer", Some("Copywriter")).unwrap();
        assert_eq!((s.category, s.from), (TaskCategory::Bug, KindFrom::Title));
        assert_eq!(suggest_kind("Monday", Some("Developer")), None);
    }

    #[test]
    fn rules_are_lower_case_and_never_name_other() {
        for (kind, words) in TITLE.iter().chain(JOB) {
            assert_ne!(*kind, TaskCategory::Other);
            for w in *words {
                assert_eq!(*w, w.to_lowercase(), "{w}");
                assert!(w.trim_end_matches('*').chars().count() > 1, "{w}");
            }
        }
    }
}
