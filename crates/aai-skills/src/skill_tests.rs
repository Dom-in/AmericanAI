use super::*;

const VALID: &str = "---\nname: pdf-processing\ndescription: Extract PDF text, fill forms, merge files. Use when handling PDFs.\nlicense: Apache-2.0\ncompatibility: Requires Python 3.14+ and uv\nmetadata:\n  author: example-org\n  version: \"1.0\"\nallowed-tools: Bash(git:*) Bash(jq:*) Read\n---\n\n# PDF processing\n\nStep one.\n";

fn errors(text: &str, mode: ParseMode, dir: Option<&str>) -> Vec<Diagnostic> {
    parse_skill_md(text, mode, dir).expect_err("expected the skill to be rejected")
}

#[test]
fn parses_the_specification_example_in_strict_mode() {
    let s = parse_skill_md(VALID, ParseMode::Strict, Some("pdf-processing")).unwrap();
    assert_eq!(s.meta.name, "pdf-processing");
    assert!(s.meta.description.starts_with("Extract PDF text"));
    assert_eq!(s.meta.license.as_deref(), Some("Apache-2.0"));
    assert_eq!(
        s.meta.compatibility.as_deref(),
        Some("Requires Python 3.14+ and uv")
    );
    assert_eq!(s.meta.metadata["author"], "example-org");
    assert_eq!(s.meta.metadata["version"], "1.0");
    assert_eq!(s.meta.allowed_tools, ["Bash(git:*)", "Bash(jq:*)", "Read"]);
    assert_eq!(s.body, "# PDF processing\n\nStep one.");
    assert_eq!(s.body_start_line, 12);
    assert!(s.warnings.is_empty());
}

#[test]
fn minimal_skill_with_crlf_and_bom() {
    let text = "\u{feff}---\r\nname: a\r\ndescription: Does a thing.\r\n---\r\nBody\r\n";
    let s = parse_skill_md(text, ParseMode::Strict, Some("a")).unwrap();
    assert_eq!(s.meta.name, "a");
    assert_eq!(s.body, "Body");
}

#[test]
fn block_scalar_descriptions_are_supported() {
    let text = "---\nname: notes\ndescription: >\n  Folded text\n  over two lines.\n---\nBody\n";
    let s = parse_skill_md(text, ParseMode::Strict, None).unwrap();
    assert_eq!(s.meta.description, "Folded text over two lines.");
}

#[test]
fn missing_frontmatter_and_unclosed_frontmatter() {
    let e = errors("# Just markdown\n", ParseMode::Compatible, None);
    assert_eq!(e[0].line, Some(1));
    assert!(e[0].message.contains("first line must be `---`"));
    let e = errors(
        "---\nname: a\ndescription: b\n",
        ParseMode::Compatible,
        None,
    );
    assert!(e[0].message.contains("never closed"));
}

#[test]
fn invalid_yaml_reports_the_file_line() {
    let text = "---\nname: a\ndescription: b\nmetadata:\n  key: [unclosed\n---\nBody\n";
    let e = errors(text, ParseMode::Compatible, None);
    assert!(e[0].message.contains("not valid YAML"), "{}", e[0]);
    let line = e[0].line.expect("YAML errors carry a line");
    assert!((5..=6).contains(&line), "line {line}");
}

#[test]
fn missing_required_fields_are_all_reported() {
    let e = errors(
        "---\nlicense: MIT\n---\nBody\n",
        ParseMode::Compatible,
        None,
    );
    let fields: Vec<_> = e.iter().filter_map(|d| d.field.as_deref()).collect();
    assert_eq!(fields, ["name", "description"]);
    assert!(e.iter().all(|d| d.message == "missing required field"));
}

#[test]
fn name_rules_with_line_numbers() {
    let cases = [
        ("PDF-Processing", "must be lowercase"),
        ("-pdf", "must not start or end with a hyphen"),
        ("pdf-", "must not start or end with a hyphen"),
        ("pdf--processing", "consecutive hyphens"),
        (
            "pdf_processing",
            "only lowercase letters, digits and hyphens",
        ),
        (
            "pdf processing",
            "only lowercase letters, digits and hyphens",
        ),
    ];
    for (name, want) in cases {
        let text = format!("---\ndescription: d\nname: \"{name}\"\n---\nBody\n");
        let e = errors(&text, ParseMode::Strict, None);
        assert!(e.iter().any(|d| d.message.contains(want)), "{name}: {e:?}");
        assert!(
            e.iter()
                .all(|d| d.line == Some(3) && d.field.as_deref() == Some("name")),
            "{name}: {e:?}"
        );
    }
    let long = "a".repeat(65);
    let long_text = format!("---\nname: {long}\ndescription: d\n---\nB\n");
    let e = errors(&long_text, ParseMode::Strict, None);
    assert!(e[0].message.contains("65 characters; the limit is 64"));
    // Compatible mode loads such skills and reports the deviation instead.
    let tolerated = parse_skill_md(&long_text, ParseMode::Compatible, None).unwrap();
    assert!(tolerated.warnings[0].message.contains("65 characters"));
    let tolerated = parse_skill_md(
        "---\nname: PDF_Tools\ndescription: d\n---\nB\n",
        ParseMode::Compatible,
        None,
    )
    .unwrap();
    assert_eq!(tolerated.meta.name, "PDF_Tools");
    assert_eq!(tolerated.warnings.len(), 2, "{:?}", tolerated.warnings);
    // ...but never a name that is unsafe as a directory name or absurdly long.
    for bad in ["../evil", "a/b", "nul", "trailing.", "C:evil", ""] {
        let text = format!("---\nname: \"{bad}\"\ndescription: d\n---\nB\n");
        let e = errors(&text, ParseMode::Compatible, None);
        assert!(
            e[0].field.as_deref() == Some("name") && e[0].line == Some(2),
            "{bad}: {e:?}"
        );
    }
    let huge = format!("---\nname: {}\ndescription: d\n---\nB\n", "a".repeat(201));
    assert!(parse_skill_md(&huge, ParseMode::Compatible, None).is_err());
    let max = format!("---\nname: {}\ndescription: d\n---\nB\n", "a".repeat(64));
    assert!(parse_skill_md(&max, ParseMode::Strict, None).is_ok());
    // Non-ASCII lowercase letters are accepted, as by the reference validator.
    assert!(
        parse_skill_md(
            "---\nname: données-café\ndescription: d\n---\nB\n",
            ParseMode::Strict,
            None
        )
        .is_ok()
    );
}

#[test]
fn length_limits_on_description_and_compatibility() {
    let text = format!("---\nname: a\ndescription: {}\n---\nB\n", "d".repeat(1025));
    let e = errors(&text, ParseMode::Compatible, None);
    assert_eq!(e[0].line, Some(3));
    assert!(e[0].message.contains("1025 characters; the limit is 1024"));
    let text = format!(
        "---\nname: a\ndescription: d\ncompatibility: {}\n---\nB\n",
        "c".repeat(501)
    );
    let e = errors(&text, ParseMode::Compatible, None);
    assert_eq!(
        (e[0].line, e[0].field.as_deref()),
        (Some(4), Some("compatibility"))
    );
    let e = errors(
        "---\nname: a\ndescription: \"\"\n---\nB\n",
        ParseMode::Compatible,
        None,
    );
    assert!(e[0].message.contains("must not be empty"));
}

#[test]
fn wrong_types_are_errors() {
    let e = errors(
        "---\nname: 123\ndescription: [a, b]\n---\nB\n",
        ParseMode::Compatible,
        None,
    );
    assert!(e.iter().any(|d| d.field.as_deref() == Some("name")
        && d.message.contains("must be a string, found a number")));
    assert!(
        e.iter().any(
            |d| d.field.as_deref() == Some("description") && d.message.contains("found a list")
        )
    );
    let e = errors(
        "---\nname: a\ndescription: d\nmetadata: nope\n---\nB\n",
        ParseMode::Compatible,
        None,
    );
    assert!(e[0].message.contains("must be a mapping"));
}

#[test]
fn strict_rejects_what_compatible_tolerates() {
    let text = "---\nname: my-skill\ndescription: d\nmetadata:\n  version: 2\nallowed-tools:\n  - Read\n  - Bash(git add:*)\nargument-hint: file\n---\nBody\n";
    let e = errors(text, ParseMode::Strict, Some("other-dir"));
    assert!(
        e.iter()
            .any(|d| d.field.as_deref() == Some("argument-hint") && d.line == Some(9))
    );
    assert!(e.iter().any(|d| d.field.as_deref() == Some("metadata")));
    assert!(
        e.iter()
            .any(|d| d.field.as_deref() == Some("allowed-tools"))
    );
    assert!(e.iter().any(|d| {
        d.message
            .contains("must match the skill's directory name `other-dir`")
    }));

    let s = parse_skill_md(text, ParseMode::Compatible, Some("other-dir")).unwrap();
    assert_eq!(s.meta.metadata["version"], "2");
    assert_eq!(s.meta.allowed_tools, ["Read", "Bash(git add:*)"]);
    assert_eq!(s.meta.extra["argument-hint"], "file");
    assert_eq!(s.warnings.len(), 4);
}

#[test]
fn unquoted_colons_are_repaired_in_compatible_mode_only() {
    let text =
        "---\nname: pdf\ndescription: Use this skill when: the user asks about \"PDFs\"\n---\nB\n";
    let e = errors(text, ParseMode::Strict, None);
    assert!(e[0].message.contains("not valid YAML"));
    let s = parse_skill_md(text, ParseMode::Compatible, None).unwrap();
    assert_eq!(
        s.meta.description,
        "Use this skill when: the user asks about \"PDFs\""
    );
    assert_eq!(s.warnings.len(), 1);
    assert_eq!(
        (s.warnings[0].line, s.warnings[0].field.as_deref()),
        (Some(3), Some("description"))
    );
    // Anything the repair cannot fix is still an error.
    let broken = "---\nname: pdf\ndescription: when: x\nmetadata: [unclosed\n---\nB\n";
    assert!(parse_skill_md(broken, ParseMode::Compatible, None).is_err());
}

#[test]
fn duplicate_keys_are_rejected() {
    let e = errors(
        "---\nname: a\nname: b\ndescription: d\n---\nB\n",
        ParseMode::Compatible,
        None,
    );
    assert!(e[0].message.contains("not valid YAML"));
}

#[test]
fn tool_splitting_respects_parentheses() {
    assert_eq!(
        split_tools("Bash(git add:*)  Read,Write Read"),
        ["Bash(git add:*)", "Read", "Write"]
    );
    assert!(split_tools("   ").is_empty());
}

#[test]
fn reads_a_standard_skill_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("pdf-processing");
    std::fs::create_dir_all(root.join("references")).unwrap();
    std::fs::create_dir_all(root.join("scripts")).unwrap();
    std::fs::create_dir_all(root.join("assets")).unwrap();
    std::fs::write(root.join("SKILL.md"), VALID).unwrap();
    std::fs::write(root.join("references/REFERENCE.md"), "ref").unwrap();
    std::fs::write(root.join("scripts/extract.py"), "print(1)").unwrap();
    std::fs::write(root.join("assets/template.txt"), "t").unwrap();
    std::fs::write(root.join("LICENSE.txt"), "l").unwrap();
    let folder = read_skill_dir(&root, ParseMode::Strict, &Limits::default()).unwrap();
    assert_eq!(folder.skill.meta.name, "pdf-processing");
    let kinds: Vec<_> = folder
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.kind))
        .collect();
    use FileKind::*;
    assert_eq!(
        kinds,
        [
            ("LICENSE.txt", Other),
            ("SKILL.md", Instructions),
            ("assets/template.txt", Asset),
            ("references/REFERENCE.md", Reference),
            ("scripts/extract.py", Script)
        ]
    );
    assert_eq!(
        folder.files[1].sha256,
        crate::inventory::sha256_hex(VALID.as_bytes())
    );
}

#[test]
fn missing_skill_md_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("README.md"), "x").unwrap();
    let e = read_skill_dir(dir.path(), ParseMode::Compatible, &Limits::default()).unwrap_err();
    assert!(
        e.to_string().contains("missing required file SKILL.md"),
        "{e}"
    );
}
