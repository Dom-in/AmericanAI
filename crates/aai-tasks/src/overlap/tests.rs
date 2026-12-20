use super::*;
use aai_core::OverlapMode;
use aai_core::id::TaskId;

fn fp(files: &[&str]) -> Footprint {
    let mut f = Footprint::default();
    for p in files {
        f.add_file(p, None);
    }
    f
}

#[test]
fn paths_are_found_in_prose_and_normalised() {
    let text = "Fix the bug in `crates/aai-tasks/src/scheduler.rs:120` and .\\apps\\desktop\\src\\App.tsx, \
                see https://example.com/a/b.rs, update Cargo.toml and the docs/ folder; e.g. v0.1.1 \
                and/or ../secret.rs or /etc/passwd.txt (also ./README.md).";
    assert_eq!(
        path_mentions(text),
        vec![
            "crates/aai-tasks/src/scheduler.rs",
            "apps/desktop/src/App.tsx",
            "Cargo.toml",
            "docs/",
            "README.md",
        ]
    );
}

#[test]
fn bare_names_need_a_code_extension() {
    assert_eq!(path_mentions("open notes.docxx and lib.rs"), vec!["lib.rs"]);
    assert!(path_mentions("version 1.2 and i.e. done.").is_empty());
}

#[test]
fn text_prediction_has_files_and_their_folders_as_modules() {
    let f = predict_from_text("Edit src/db/pool.rs and src/db/mod.rs; tidy crates/aai-git/");
    assert_eq!(
        f.files.iter().cloned().collect::<Vec<_>>(),
        vec!["src/db/mod.rs", "src/db/pool.rs"]
    );
    assert_eq!(
        f.modules.iter().cloned().collect::<Vec<_>>(),
        vec!["crates/aai-git", "src/db"]
    );
    assert!(predict_from_text("Write a haiku about spring").is_empty());
}

#[test]
fn symbols_are_camel_or_snake_identifiers() {
    assert_eq!(
        symbol_mentions("Change TaskService::plan_assignments and the Board; ok the World"),
        vec!["TaskService", "plan_assignments"]
    );
}

#[test]
fn file_overlap_and_module_overlap_are_told_apart() {
    let (a, b) = (TaskId::new(), TaskId::new());
    let o = overlap_between(a, &fp(&["src/a.rs", "src/b.rs"]), b, &fp(&["src/b.rs"])).unwrap();
    assert_eq!(o.files, vec!["src/b.rs"]);
    assert!(o.on_files());
    assert_eq!(o.reason(), "both are expected to change src/b.rs");

    let o = overlap_between(a, &fp(&["src/a.rs"]), b, &fp(&["src/c.rs"])).unwrap();
    assert!(!o.on_files());
    assert_eq!(o.modules, vec!["src"]);
    assert_eq!(o.reason(), "both are expected to work in src");

    // A module named as a folder contains the modules of files under it.
    let mut whole = Footprint::default();
    whole.add_module("crates/aai-git");
    let o = overlap_between(a, &whole, b, &fp(&["crates/aai-git/src/lib.rs"])).unwrap();
    assert_eq!(o.modules, vec!["crates/aai-git/src"]);

    // Prefixes of names are not containment, and `.` contains nothing else.
    assert!(overlap_between(a, &fp(&["src2/x.rs"]), b, &fp(&["src/x.rs"])).is_none());
    assert!(overlap_between(a, &fp(&["README.md"]), b, &fp(&["src/x.rs"])).is_none());
    assert!(overlap_between(a, &Footprint::default(), b, &fp(&["src/x.rs"])).is_none());
}

#[test]
fn serialize_holds_on_shared_files_and_warn_runs() {
    let (a, b, c) = (TaskId::new(), TaskId::new(), TaskId::new());
    let under_way = vec![(b, fp(&["src/lib.rs"])), (c, fp(&["web/app.ts"]))];
    let mine = fp(&["src/lib.rs", "src/new.rs"]);

    let held = admit(a, &mine, &under_way, OverlapMode::Serialize);
    assert!(!held.runs());
    assert_eq!(held.overlaps().len(), 1);
    assert_eq!(held.overlaps()[0].other, b);

    let warned = admit(a, &mine, &under_way, OverlapMode::Warn);
    assert!(warned.runs());
    assert!(matches!(warned, Admission::RunWithWarning(ref o) if o.len() == 1));

    // Only a shared module: a warning even when serialising.
    let near = admit(
        a,
        &fp(&["src/other.rs"]),
        &under_way,
        OverlapMode::Serialize,
    );
    assert!(matches!(near, Admission::RunWithWarning(_)));

    // Nothing shared, nothing predicted, or only itself under way: it runs.
    assert_eq!(
        admit(a, &fp(&["docs/x.md"]), &under_way, OverlapMode::Serialize),
        Admission::Run
    );
    assert_eq!(
        admit(a, &Footprint::default(), &under_way, OverlapMode::Serialize),
        Admission::Run
    );
    assert_eq!(
        admit(a, &mine, &[(a, mine.clone())], OverlapMode::Serialize),
        Admission::Run
    );
}

#[test]
fn a_parallel_batch_runs_the_first_of_each_overlapping_pair() {
    let (a, b, c, d) = (TaskId::new(), TaskId::new(), TaskId::new(), TaskId::new());
    let batch = vec![
        (a, fp(&["src/x.rs"])),
        (b, fp(&["src/x.rs", "src/y.rs"])),
        (c, fp(&["src/y.rs"])),
        (d, fp(&["web/z.ts"])),
        (a, fp(&["web/z.ts"])), // repeated: decided once
    ];
    let plan = plan_parallel(&batch, &[], OverlapMode::Serialize);
    let runs: Vec<(TaskId, bool)> = plan.iter().map(|(t, d)| (*t, d.runs())).collect();
    // b is held behind a; c only shared a file with b, which is not running.
    assert_eq!(runs, vec![(a, true), (b, false), (c, true), (d, true)]);

    let plan = plan_parallel(&batch, &[], OverlapMode::Warn);
    assert!(plan.iter().all(|(_, d)| d.runs()));
    assert!(matches!(plan[1].1, Admission::RunWithWarning(_)));
}

#[test]
fn admission_serialises_with_its_overlaps() {
    let (a, b) = (TaskId::new(), TaskId::new());
    let d = admit(
        a,
        &fp(&["src/a.rs"]),
        &[(b, fp(&["src/a.rs"]))],
        OverlapMode::Serialize,
    );
    let v = serde_json::to_value(&d).unwrap();
    assert_eq!(v["decision"], "hold");
    assert_eq!(v["overlaps"][0]["files"][0], "src/a.rs");
}
