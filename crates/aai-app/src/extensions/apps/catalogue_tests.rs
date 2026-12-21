use super::*;
use serde_json::{Value, json};

fn entry() -> Value {
    json!({
        "id": "example",
        "name": "Example",
        "publisher": "Example Inc.",
        "provenance": "official",
        "category": "coding",
        "featured": false,
        "version": "hosted",
        "summary": "One line.",
        "description": "More.",
        "website": "https://example.com",
        "privacy_url": null,
        "source_url": "https://github.com/example/example-mcp",
        "docs_url": null,
        "license": "MIT",
        "connect": { "kind": "remote", "url": "https://mcp.example.com/mcp", "auth": { "kind": "bearer", "need": "token" } },
        "needs": [{ "id": "token", "kind": "api_token", "label": "Token", "help_url": null, "hint": null }],
        "capabilities": [{ "group": "Read things", "access": "read" }],
        "example_prompts": [],
        "price_note": "AmericanAI does not charge for it.",
        "subscription_note": null
    })
}

fn parse(apps: Vec<Value>) -> CoreResult<Catalogue> {
    parse_catalogue(&json!({ "format": 1, "checked": "2026-12-19", "apps": apps }).to_string())
}

fn with(mut v: Value, f: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Value {
    f(v.as_object_mut().unwrap());
    v
}

#[test]
fn the_shipped_catalogue_parses_and_every_entry_names_its_source() {
    let catalogue = builtin_catalogue().unwrap();
    assert!(!catalogue.apps.is_empty());
    for app in &catalogue.apps {
        assert!(app.source_url.starts_with("https://"), "{}", app.id);
        assert!(!app.license.is_empty(), "{}", app.id);
        // Paid services are never called free; only open-source local tools may say so.
        if app.price_note.to_lowercase().contains("free") {
            assert!(
                matches!(app.connect, Connect::Local { .. } | Connect::Builtin { .. }),
                "{} calls itself free",
                app.id
            );
        }
    }
    // Telegram is the built-in phone link, not a second integration.
    let telegram = catalogue.apps.iter().find(|a| a.id == "telegram").unwrap();
    assert_eq!(telegram.support(), Support::Builtin);
}

#[test]
fn every_shipped_summary_is_in_every_language() {
    for app in &builtin_catalogue().unwrap().apps {
        for locale in SUMMARY_LOCALES {
            assert!(
                app.summaries.contains_key(locale),
                "{} has no {locale} summary",
                app.id
            );
        }
    }
}

#[test]
fn summaries_are_optional_and_checked() {
    // An entry without translations still parses (catalogues written before them).
    let parsed = parse(vec![entry()]).unwrap();
    assert!(parsed.apps[0].summaries.is_empty());
    let ok = with(entry(), |o| {
        o.insert("summaries".into(), json!({ "pl": "Jedna linia." }));
    });
    assert_eq!(
        parse(vec![ok]).unwrap().apps[0].summaries["pl"],
        "Jedna linia."
    );
    for bad in [
        json!({ "xx": "Text." }),
        json!({ "pl": " " }),
        json!({ "pl": "a".repeat(301) }),
    ] {
        let app = with(entry(), |o| {
            o.insert("summaries".into(), bad.clone());
        });
        assert!(parse(vec![app]).is_err(), "{bad}");
    }
}

#[test]
fn a_valid_entry_parses() {
    let c = parse(vec![entry()]).unwrap();
    assert_eq!(c.apps[0].support(), Support::Supported);
}

#[test]
fn an_entry_without_a_source_url_is_refused() {
    let missing = with(entry(), |o| {
        o.remove("source_url");
    });
    let err = parse(vec![missing]).unwrap_err().to_string();
    assert!(err.contains("source_url"), "{err}");
    let empty = with(entry(), |o| {
        o.insert("source_url".into(), json!(""));
    });
    assert!(parse(vec![empty]).is_err());
    let plain = with(entry(), |o| {
        o.insert("source_url".into(), json!("http://github.com/x/y"));
    });
    assert!(parse(vec![plain]).is_err());
}

#[test]
fn an_entry_without_a_license_or_with_unknown_fields_is_refused() {
    let no_license = with(entry(), |o| {
        o.insert("license".into(), json!(" "));
    });
    assert!(parse(vec![no_license]).is_err());
    let rating = with(entry(), |o| {
        o.insert("rating".into(), json!(4.9));
    });
    assert!(
        parse(vec![rating]).is_err(),
        "no ratings or counts in the data"
    );
}

#[test]
fn a_connection_must_only_use_declared_secrets() {
    let undeclared = with(entry(), |o| {
        o.insert("needs".into(), json!([]));
    });
    assert!(parse(vec![undeclared]).is_err());
    let setting_as_bearer = with(entry(), |o| {
        o.insert(
            "needs".into(),
            json!([{ "id": "token", "kind": "setting", "label": "T", "help_url": null, "hint": null }]),
        );
    });
    assert!(parse(vec![setting_as_bearer]).is_err());
}

#[test]
fn remote_servers_must_be_https_and_ids_unique() {
    let plain = with(entry(), |o| {
        o.insert(
            "connect".into(),
            json!({ "kind": "remote", "url": "http://mcp.example.com", "auth": { "kind": "none" } }),
        );
    });
    assert!(parse(vec![plain]).is_err());
    assert!(parse(vec![entry(), entry()]).is_err());
    let bad_id = with(entry(), |o| {
        o.insert("id".into(), json!("Bad Id"));
    });
    assert!(parse(vec![bad_id]).is_err());
}

#[test]
fn oauth_only_servers_are_listed_but_not_connectable() {
    let oauth = with(entry(), |o| {
        o.insert(
            "connect".into(),
            json!({ "kind": "remote", "url": "https://mcp.example.com", "auth": { "kind": "oauth" } }),
        );
        o.insert(
            "needs".into(),
            json!([{ "id": "oauth", "kind": "oauth", "label": "Sign in", "help_url": null, "hint": null }]),
        );
    });
    let c = parse(vec![oauth]).unwrap();
    assert_eq!(c.apps[0].support(), Support::OauthNotSupported);
}

#[test]
fn an_unknown_format_is_refused() {
    let json = json!({ "format": 2, "checked": "x", "apps": [] }).to_string();
    assert!(parse_catalogue(&json).is_err());
}

/// Where every entry was read; see the page itself.
const SOURCES: &str = include_str!("../../../../../docs/integrations/APPS.md");

#[test]
fn every_app_is_in_the_record_of_sources() {
    for app in &builtin_catalogue().unwrap().apps {
        let source = app.docs_url.as_deref().unwrap_or(&app.source_url);
        let row = SOURCES
            .lines()
            .find(|l| l.starts_with(&format!("| `{}` |", app.id)))
            .unwrap_or_else(|| panic!("{} is missing in docs/integrations/APPS.md", app.id));
        assert!(row.contains(source), "{}: {row}", app.id);
    }
}

#[test]
fn local_programs_are_pinned_to_the_version_shown() {
    for app in &builtin_catalogue().unwrap().apps {
        let Connect::Local { command, args, .. } = &app.connect else {
            continue;
        };
        let pin = match command.as_str() {
            "npx" => format!("@{}", app.version),
            "uvx" => format!("=={}", app.version),
            other => panic!("{}: no rule for {other}", app.id),
        };
        assert!(
            args.iter().any(|a| a.ends_with(&pin)),
            "{} starts {args:?}, not version {}",
            app.id,
            app.version
        );
    }
}

#[test]
fn browser_sign_in_apps_ask_for_nothing_else() {
    for app in &builtin_catalogue().unwrap().apps {
        let oauth = app.needs.iter().any(|n| n.kind == NeedKind::Oauth);
        assert_eq!(
            oauth,
            app.support() == Support::OauthNotSupported,
            "{}",
            app.id
        );
        if oauth {
            assert_eq!(app.needs.len(), 1, "{}", app.id);
        }
    }
}

/// What the owner presses Connect on must turn into a server `aai-mcp` takes.
#[test]
fn every_connectable_app_makes_a_valid_server() {
    use crate::extensions::apps::model::{https_setting, transport};
    for app in &builtin_catalogue().unwrap().apps {
        if app.support() != Support::Supported {
            continue;
        }
        let mut refs = BTreeMap::new();
        let mut settings = BTreeMap::new();
        for need in &app.needs {
            if need.kind.is_secret() {
                refs.insert(need.id.clone(), format!("mcp.app.{}.x.{}", app.id, need.id));
            } else {
                let value = "https://example.com:6333".to_string();
                https_setting(&need.label, &value).unwrap();
                settings.insert(need.id.clone(), value);
            }
        }
        let server = transport(app, &refs, &settings).unwrap_or_else(|e| panic!("{}: {e}", app.id));
        aai_mcp::config::validate(&app.name, &server).unwrap_or_else(|e| panic!("{}: {e}", app.id));
    }
}
