use super::*;
use zip::write::SimpleFileOptions;

fn build_zip(path: &Path, build: impl FnOnce(&mut zip::ZipWriter<fs::File>)) {
    let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
    build(&mut w);
    w.finish().unwrap();
}

fn add(w: &mut zip::ZipWriter<fs::File>, name: &str, body: &[u8]) {
    w.start_file(
        name,
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
    )
    .unwrap();
    w.write_all(body).unwrap();
}

fn tree(dir: &Path) -> Vec<String> {
    crate::inventory::inventory(dir, &Limits::default())
        .unwrap()
        .into_iter()
        .map(|f| f.path)
        .collect()
}

#[test]
fn extracts_a_normal_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let zip_path = tmp.path().join("ok.zip");
    build_zip(&zip_path, |w| {
        w.add_directory("skill/", SimpleFileOptions::default())
            .unwrap();
        add(
            w,
            "skill/SKILL.md",
            b"---\nname: skill\ndescription: d\n---\nBody\n",
        );
        add(w, "skill/references/a.md", b"reference");
    });
    let dest = tmp.path().join("out");
    fs::create_dir(&dest).unwrap();
    let ingest = extract_zip(&zip_path, &dest, &Limits::default()).unwrap();
    assert!(ingest.findings.is_empty(), "{:?}", ingest.findings);
    assert_eq!(ingest.files_written, 2);
    assert_eq!(tree(&dest), ["skill/SKILL.md", "skill/references/a.md"]);
    assert_eq!(
        fs::read(dest.join("skill/references/a.md")).unwrap(),
        b"reference"
    );
}

#[test]
fn zip_slip_absolute_and_windows_paths_are_not_extracted() {
    let tmp = tempfile::tempdir().unwrap();
    let zip_path = tmp.path().join("evil.zip");
    let evil = [
        "../escape.txt",
        "skill/../../escape2.txt",
        "/abs/escape3.txt",
        "C:/Windows/escape4.txt",
        "..\\escape5.txt",
        "skill/NUL",
        "skill/notes.md:stream",
        "\\\\server\\share\\escape6.txt",
        "skill/trailing./x.md",
    ];
    build_zip(&zip_path, |w| {
        add(w, "skill/SKILL.md", b"ok");
        for name in evil {
            add(w, name, b"evil");
        }
        add(w, "skill/skill.md", b"duplicate by case");
    });
    let root = tmp.path().join("root");
    let dest = root.join("inner").join("out");
    fs::create_dir_all(&dest).unwrap();
    let ingest = extract_zip(&zip_path, &dest, &Limits::default()).unwrap();
    assert_eq!(
        tree(&dest),
        ["skill/SKILL.md"],
        "only the safe entry may be written"
    );
    // Nothing appeared anywhere above the destination.
    assert_eq!(tree(&root), ["inner/out/skill/SKILL.md"]);
    let unsafe_paths = ingest
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::ArchiveUnsafePath)
        .count();
    assert_eq!(unsafe_paths, evil.len() + 1, "{:#?}", ingest.findings);
    assert!(
        ingest
            .findings
            .iter()
            .filter(|f| f.message.contains("unsafe archive path"))
            .all(|f| f.severity == Severity::Critical)
    );
}

#[test]
fn symlink_entries_are_not_extracted() {
    let tmp = tempfile::tempdir().unwrap();
    let zip_path = tmp.path().join("link.zip");
    build_zip(&zip_path, |w| {
        add(w, "skill/SKILL.md", b"ok");
        w.add_symlink("skill/passwd", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        w.add_symlink("skill/up", "../../..", SimpleFileOptions::default())
            .unwrap();
    });
    let dest = tmp.path().join("out");
    fs::create_dir(&dest).unwrap();
    let ingest = extract_zip(&zip_path, &dest, &Limits::default()).unwrap();
    assert_eq!(tree(&dest), ["skill/SKILL.md"]);
    let links: Vec<_> = ingest
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::LinkSkipped)
        .collect();
    assert_eq!(links.len(), 2);
    assert!(links.iter().all(|f| f.severity == Severity::Critical));
}

#[test]
fn decompression_bomb_is_stopped_by_ratio() {
    let tmp = tempfile::tempdir().unwrap();
    let zip_path = tmp.path().join("bomb.zip");
    // 8 MiB of zeros compresses to a few kilobytes: far beyond 100:1.
    build_zip(&zip_path, |w| {
        add(w, "skill/zeros.bin", &vec![0u8; 8 * 1024 * 1024])
    });
    assert!(fs::metadata(&zip_path).unwrap().len() < 64 * 1024);
    let dest = tmp.path().join("out");
    fs::create_dir(&dest).unwrap();
    let err = extract_zip(&zip_path, &dest, &Limits::default()).unwrap_err();
    assert!(
        matches!(&err, SkillError::LimitExceeded(m) if m.contains("decompression bomb")),
        "{err}"
    );
    // Extraction stopped early: nowhere near the full 8 MiB reached the disk.
    let on_disk = fs::metadata(dest.join("skill/zeros.bin"))
        .map(|m| m.len())
        .unwrap_or(0);
    assert!(
        on_disk < 2 * 1024 * 1024,
        "{on_disk} bytes written before the limit tripped"
    );
}

#[test]
fn total_size_file_size_and_count_limits() {
    let tmp = tempfile::tempdir().unwrap();
    let zip_path = tmp.path().join("big.zip");
    build_zip(&zip_path, |w| {
        for i in 0..10 {
            // Incompressible-ish content so the ratio rule is not what trips.
            let body: Vec<u8> = (0..4096u32)
                .map(|n| (n.wrapping_mul(2654435761).wrapping_add(i) >> 13) as u8)
                .collect();
            add(w, &format!("skill/f{i}.bin"), &body);
        }
    });
    let attempt = |limits: Limits| {
        let dest = tempfile::tempdir().unwrap();
        extract_zip(&zip_path, dest.path(), &limits).map(|i| i.files_written)
    };
    assert_eq!(attempt(Limits::default()).unwrap(), 10);
    let e = attempt(Limits {
        max_total_bytes: 10_000,
        ..Limits::default()
    })
    .unwrap_err();
    assert!(
        matches!(&e, SkillError::LimitExceeded(m) if m.contains("unpacked content")),
        "{e}"
    );
    let e = attempt(Limits {
        max_file_bytes: 1000,
        ..Limits::default()
    })
    .unwrap_err();
    assert!(matches!(e, SkillError::LimitExceeded(_)), "{e}");
    let e = attempt(Limits {
        max_files: 5,
        ..Limits::default()
    })
    .unwrap_err();
    assert!(
        matches!(&e, SkillError::LimitExceeded(m) if m.contains("entries")),
        "{e}"
    );
    let e = attempt(Limits {
        max_archive_bytes: 100,
        ..Limits::default()
    })
    .unwrap_err();
    assert!(
        matches!(&e, SkillError::LimitExceeded(m) if m.contains("archive is larger")),
        "{e}"
    );
}

#[test]
fn garbage_is_not_an_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("x.zip");
    fs::write(&path, b"this is not a zip file at all").unwrap();
    let dest = tmp.path().join("out");
    fs::create_dir(&dest).unwrap();
    assert!(matches!(
        extract_zip(&path, &dest, &Limits::default()),
        Err(SkillError::Archive(_))
    ));
}

#[test]
fn copy_folder_skips_vcs_and_enforces_limits() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    fs::create_dir_all(src.join(".git/objects")).unwrap();
    fs::create_dir_all(src.join("references")).unwrap();
    fs::write(src.join(".git/objects/blob"), "x").unwrap();
    fs::write(src.join("SKILL.md"), "skill").unwrap();
    fs::write(src.join("references/a.md"), "aaaa").unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let ingest = copy_folder(&src, &dest, &Limits::default()).unwrap();
    assert_eq!(tree(&dest), ["SKILL.md", "references/a.md"]);
    assert_eq!(ingest.bytes_written, 9);
    assert!(
        ingest
            .findings
            .iter()
            .any(|f| f.file.as_deref() == Some(".git"))
    );

    let dest2 = tmp.path().join("dest2");
    fs::create_dir(&dest2).unwrap();
    let e = copy_folder(
        &src,
        &dest2,
        &Limits {
            max_total_bytes: 6,
            ..Limits::default()
        },
    )
    .unwrap_err();
    assert!(matches!(e, SkillError::LimitExceeded(_)));
}

#[cfg(windows)]
#[test]
fn copy_folder_does_not_follow_junctions() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "secret").unwrap();
    let src = tmp.path().join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("SKILL.md"), "skill").unwrap();
    // `mklink /J` creates a directory junction without needing any privilege.
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(src.join("link"))
        .arg(&outside)
        .output()
        .expect("cmd is available on Windows");
    assert!(
        status.status.success(),
        "mklink failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let ingest = copy_folder(&src, &dest, &Limits::default()).unwrap();
    assert_eq!(
        tree(&dest),
        ["SKILL.md"],
        "the junction's target must not be copied"
    );
    assert!(
        ingest
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::LinkSkipped && f.file.as_deref() == Some("link"))
    );
}
