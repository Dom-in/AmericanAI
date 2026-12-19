//! Unit tests of requirement parsing and checking.
use super::*;

struct FakeHost;
impl HostProbe for FakeHost {
    fn os(&self) -> String {
        "linux".into()
    }
    fn has_program(&self, name: &str) -> bool {
        name == "git"
    }
    fn env_state(&self, name: &str) -> EnvState {
        match name {
            "HOME" => EnvState::Set,
            "EMPTY" => EnvState::Empty,
            _ => EnvState::Missing,
        }
    }
}

fn meta(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn declarations_are_parsed_and_deduplicated() {
    let (req, problems) = Requirements::from_metadata(&meta(&[
        (REQUIRES_BINS, "git, rg git"),
        (REQUIRES_ENV, "HOME"),
        (REQUIRES_OS, "Linux windows"),
    ]));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(req.programs, ["git", "rg"]);
    assert_eq!(req.env_vars, ["HOME"]);
    assert_eq!(req.os, ["linux", "windows"]);
    assert!(req.validate().is_ok());
    let mut back = BTreeMap::new();
    req.write_metadata(&mut back);
    assert_eq!(Requirements::from_metadata(&back).0, req);
}

#[test]
fn malformed_declarations_are_reported_not_ignored() {
    let (req, problems) = Requirements::from_metadata(&meta(&[
        (REQUIRES_BINS, "/usr/bin/git C:\\tools\\x.exe ..evil ok"),
        (REQUIRES_ENV, "TOKEN=abc123 9BAD GOOD_ONE"),
        (REQUIRES_OS, "amiga"),
    ]));
    assert_eq!(req.programs, ["ok"]);
    assert_eq!(req.env_vars, ["GOOD_ONE"]);
    assert!(req.os.is_empty());
    assert_eq!(problems.len(), 6, "{problems:?}");
    assert!(
        problems
            .iter()
            .all(|p| p.kind == RequirementKind::Declaration)
    );
    let value = problems
        .iter()
        .find(|p| p.name.starts_with("TOKEN"))
        .unwrap();
    assert!(
        value.reason.contains("only the variable's name"),
        "{value:?}"
    );
    let report = check(req, problems, &FakeHost);
    assert!(!report.satisfied);
}

#[test]
fn check_reports_each_unmet_requirement_with_a_reason() {
    let req = Requirements {
        programs: vec!["git".into(), "rg".into()],
        env_vars: vec!["HOME".into(), "EMPTY".into(), "NOPE".into()],
        os: vec!["windows".into()],
    };
    let report = check(req, Vec::new(), &FakeHost);
    assert!(!report.satisfied);
    let kinds: Vec<_> = report
        .unmet
        .iter()
        .map(|u| (u.kind, u.name.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            (RequirementKind::Os, "linux"),
            (RequirementKind::Program, "rg"),
            (RequirementKind::EnvVar, "EMPTY"),
            (RequirementKind::EnvVar, "NOPE"),
        ]
    );
    assert!(report.unmet[2].reason.contains("set but empty"));
    let ok = check(
        Requirements {
            programs: vec!["git".into()],
            env_vars: vec!["HOME".into()],
            os: vec!["linux".into()],
        },
        Vec::new(),
        &FakeHost,
    );
    assert!(ok.satisfied && ok.unmet.is_empty());
    assert!(check(Requirements::default(), Vec::new(), &FakeHost).satisfied);
}

#[test]
fn the_real_host_finds_nothing_for_impossible_names() {
    let host = SystemHost;
    assert!(!host.has_program("definitely-not-a-program-aai-7f3c"));
    assert!(!host.has_program("../escape"));
    assert_eq!(
        host.env_state("AAI_SURELY_UNSET_VARIABLE_7F3C"),
        EnvState::Missing
    );
    assert!(KNOWN_OS.contains(&host.os().as_str()) || !host.os().is_empty());
}
