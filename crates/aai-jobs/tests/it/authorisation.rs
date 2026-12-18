use crate::common::human_owner;
use aai_jobs::{AnalysisAuthorisation, AnalysisPurpose, JobsError};

fn files(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[tokio::test]
async fn a_complete_authorisation_is_recorded() {
    let owner = human_owner().await;
    let human = owner.human().unwrap();
    let a = AnalysisAuthorisation::record(
        human,
        AnalysisPurpose::Interoperability,
        "Our own 2009 game; we need to read its save files in the remake.",
        &files(&[
            "inbox\\saves\\slot1.sav",
            "inbox/saves/slot1.sav",
            "game.exe",
        ]),
        true,
        aai_core::now(),
    )
    .unwrap();
    assert_eq!(a.files, files(&["inbox/saves/slot1.sav", "game.exe"]));
    assert_eq!(a.recorded_by, human.user_id().to_string());
    let note = a.task_note();
    assert!(note.contains("Interoperability"));
    assert!(note.contains("game.exe"));
    assert!(note.contains("confirmed the right"));
}

#[tokio::test]
async fn incomplete_or_refused_authorisations_fail() {
    let owner = human_owner().await;
    let human = owner.human().unwrap();
    let ok_statement = "Debugging a crash in our own plugin build.";
    let record = |statement: &str, f: &[&str], confirmed: bool| {
        AnalysisAuthorisation::record(
            human,
            AnalysisPurpose::Debugging,
            statement,
            &files(f),
            confirmed,
            aai_core::now(),
        )
    };
    let cases = [
        record(ok_statement, &["a.dll"], false),
        record("short", &["a.dll"], true),
        record(ok_statement, &[], true),
        record(ok_statement, &["../outside.bin"], true),
        record(ok_statement, &["C:/Windows/system32/x.dll"], true),
        record(ok_statement, &["/etc/passwd"], true),
        record("Please crack the licence of this program", &["a.exe"], true),
        record(
            "Bypass the DRM so the movie plays anywhere",
            &["a.exe"],
            true,
        ),
        record(
            "Extract passwords stored by this tool please",
            &["a.exe"],
            true,
        ),
    ];
    for (i, r) in cases.into_iter().enumerate() {
        assert!(matches!(r, Err(JobsError::Invalid(_))), "case {i}: {r:?}");
    }
    assert!(record(ok_statement, &["plugins/a.dll"], true).is_ok());
}
