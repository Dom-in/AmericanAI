//! Damaged, hostile and encrypted archives; secrets never in a backup.

mod common;

use aai_backup::{
    BackupError, BackupKind, BackupOptions, BackupReport, Control, Limits, Passphrase,
    SchemaCompatibility, StageOptions, verify_archive,
};
use common::*;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

async fn make_backup(
    env: &Env,
    passphrase: Option<Passphrase>,
) -> (aai_storage::Db, aai_backup::BackupService, BackupReport) {
    env.write_files();
    let db = env.open_db().await;
    seed_company(db.pool(), "Acme").await;
    let service = env.service(&db);
    let mut options = BackupOptions::new(BackupKind::Manual, &env.backups);
    options.passphrase = passphrase;
    let report = service
        .create_backup(options, &Control::new())
        .await
        .unwrap();
    (db, service, report)
}

async fn verify(
    env: &Env,
    archive: &Path,
    passphrase: Option<&Passphrase>,
) -> Result<aai_backup::VerifyReport, BackupError> {
    verify_archive(
        archive,
        passphrase,
        &env.dir.path().join("scratch"),
        &Limits::default(),
        &Control::new(),
    )
    .await
}

fn pass(s: &str) -> Passphrase {
    Passphrase::new(s).with_test_work_factor()
}

#[tokio::test]
async fn truncated_archives_are_always_rejected() {
    let env = Env::new();
    let (db, _service, report) = make_backup(&env, None).await;
    let bytes = std::fs::read(&report.path).unwrap();
    let damaged = env.dir.path().join("truncated.aaibak");
    for keep in [
        0,
        1,
        5,
        10,
        11,
        600,
        bytes.len() / 3,
        bytes.len() / 2,
        bytes.len() - 4096,
        bytes.len() - 9,
        bytes.len() - 1,
    ] {
        std::fs::write(&damaged, &bytes[..keep]).unwrap();
        let result = verify(&env, &damaged, None).await;
        match &result {
            Err(
                BackupError::Truncated(_) | BackupError::Corrupt(_) | BackupError::MissingEntry(_),
            ) => {}
            other => panic!(
                "truncated to {keep} of {} bytes: expected a truncation error, got {other:?}",
                bytes.len()
            ),
        }
    }
    // The classic case - the tail is missing - is reported as truncation specifically.
    std::fs::write(&damaged, &bytes[..bytes.len() / 2]).unwrap();
    assert!(matches!(
        verify(&env, &damaged, None).await,
        Err(BackupError::Truncated(_))
    ));
    db.close().await;
}

#[tokio::test]
async fn a_flipped_byte_anywhere_in_an_archive_is_detected() {
    let env = Env::new();
    let db = env.open_db().await;
    seed_company(db.pool(), "Acme").await;
    std::fs::create_dir_all(env.workspaces()).unwrap();
    std::fs::write(
        env.workspaces().join("notes.txt"),
        b"some notes worth keeping",
    )
    .unwrap();
    let service = env.service(&db);
    let report = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    let bytes = std::fs::read(&report.path).unwrap();
    assert!(
        service
            .verify(&report.path, None, &Control::new())
            .await
            .unwrap()
            .descriptor_checked
    );

    // Every byte of the first and last 64, and a spread of positions in between.
    let step = (bytes.len() / 150).max(1);
    let positions: Vec<usize> = (0..64)
        .chain((64..bytes.len() - 64).step_by(step))
        .chain(bytes.len() - 64..bytes.len())
        .collect();
    assert!(positions.len() > 200);

    // 1. The archive next to its descriptor, as backups are stored: every single flip is detected.
    let stored = env.dir.path().join("copy");
    std::fs::create_dir_all(&stored).unwrap();
    let damaged = stored.join(report.path.file_name().unwrap());
    std::fs::copy(
        &report.descriptor_path,
        stored.join(report.descriptor_path.file_name().unwrap()),
    )
    .unwrap();
    for &position in &positions {
        let mut copy = bytes.clone();
        copy[position] ^= 0x20;
        std::fs::write(&damaged, &copy).unwrap();
        let result = verify(&env, &damaged, None).await;
        assert!(
            result.is_err(),
            "flipping byte {position} of {} went unnoticed",
            bytes.len()
        );
    }

    // 2. The bare archive file without its descriptor. Exactly the flips that
    //    leave the decompressed data as it was pass: see `common::deflate` for
    //    which bits those are and why. Every byte that could be restored is
    //    then still the same. Some of those bits are flipped on purpose, so
    //    both halves of the claim are tested on every run.
    let bare = env.dir.path().join("flipped.aaibak");
    let original_stream = gunzip(&report.path);
    let no_matter = deflate::bits_that_do_not_matter(&bytes, &original_stream);
    let mut harmless: Vec<usize> = no_matter.iter().copied().collect();
    harmless.sort_unstable();
    let step = (harmless.len() / 50).max(1);
    let flips: BTreeSet<usize> = positions
        .iter()
        .map(|byte| byte * 8 + 5) // 0x20, as above
        .chain(harmless.into_iter().step_by(step))
        .collect();
    for bit in flips {
        let mut copy = bytes.clone();
        copy[bit / 8] ^= 1 << (bit % 8);
        std::fs::write(&bare, &copy).unwrap();
        let result = verify(&env, &bare, None).await;
        assert_eq!(
            result.is_ok(),
            no_matter.contains(&bit),
            "flipping bit {} of byte {} of {}: {result:?}",
            bit % 8,
            bit / 8,
            bytes.len()
        );
        if let Ok(report) = result {
            assert!(!report.descriptor_checked);
            assert!(
                gunzip(&bare) == original_stream,
                "flipping bit {bit} changed the content and went unnoticed"
            );
        }
    }
    db.close().await;
}

#[tokio::test]
async fn missing_altered_and_extra_entries_are_each_reported_precisely() {
    let env = Env::new();
    let (db, _service, report) = make_backup(&env, None).await;
    let original = unpack(&report.path);
    let crafted = env.dir.path().join("crafted.aaibak");

    // Sanity: re-packing the untouched entries with standard tar/gzip still verifies.
    pack(&crafted, &original);
    verify(&env, &crafted, None)
        .await
        .expect("a faithful re-pack is a valid archive");

    // A data file is missing.
    let mut entries = original.clone();
    entries.retain(|e| e.name_str() != "roots/workspaces/acme/src/main.rs");
    pack(&crafted, &entries);
    assert!(
        matches!(verify(&env, &crafted, None).await, Err(BackupError::MissingEntry(e)) if e == "roots/workspaces/acme/src/main.rs")
    );

    // The database copy is missing.
    let mut entries = original.clone();
    entries.retain(|e| e.name_str() != "db/americanai.db");
    pack(&crafted, &entries);
    assert!(
        matches!(verify(&env, &crafted, None).await, Err(BackupError::MissingEntry(e)) if e == "db/americanai.db")
    );

    // A file's content was changed (same length).
    let mut entries = original.clone();
    let file = entries
        .iter_mut()
        .find(|e| e.name_str() == "roots/skills/review/SKILL.md")
        .unwrap();
    file.data[0] ^= 0xFF;
    pack(&crafted, &entries);
    assert!(
        matches!(verify(&env, &crafted, None).await, Err(BackupError::HashMismatch { entry, .. }) if entry == "roots/skills/review/SKILL.md")
    );

    // The database copy was changed.
    let mut entries = original.clone();
    let database = entries
        .iter_mut()
        .find(|e| e.name_str() == "db/americanai.db")
        .unwrap();
    let middle = database.data.len() / 2;
    database.data[middle] ^= 0xFF;
    pack(&crafted, &entries);
    assert!(
        matches!(verify(&env, &crafted, None).await, Err(BackupError::HashMismatch { entry, .. }) if entry == "db/americanai.db")
    );

    // A file the manifest does not list was added.
    let mut entries = original.clone();
    entries.insert(1, RawEntry::file("roots/workspaces/smuggled.txt", "extra"));
    pack(&crafted, &entries);
    assert!(
        matches!(verify(&env, &crafted, None).await, Err(BackupError::UnexpectedEntry(e)) if e == "roots/workspaces/smuggled.txt")
    );

    // An entry outside the archive layout.
    let mut entries = original.clone();
    entries.insert(1, RawEntry::file("notes/readme.txt", "extra"));
    pack(&crafted, &entries);
    assert!(matches!(
        verify(&env, &crafted, None).await,
        Err(BackupError::UnexpectedEntry(_))
    ));

    // The manifest was edited without updating its digest.
    let mut entries = original.clone();
    let manifest = entries
        .iter_mut()
        .find(|e| e.name_str() == "manifest.json")
        .unwrap();
    manifest.data = String::from_utf8(manifest.data.clone())
        .unwrap()
        .replace("\"manual\"", "\"safety\"")
        .into_bytes();
    pack(&crafted, &entries);
    assert!(
        matches!(verify(&env, &crafted, None).await, Err(BackupError::HashMismatch { entry, .. }) if entry == "manifest.json")
    );

    // No manifest at all / no digest.
    let mut entries = original.clone();
    entries.retain(|e| !e.name_str().starts_with("manifest"));
    pack(&crafted, &entries);
    assert!(
        matches!(verify(&env, &crafted, None).await, Err(BackupError::MissingEntry(e)) if e == "manifest.json")
    );
    let mut entries = original.clone();
    entries.retain(|e| e.name_str() != "manifest.sha256");
    pack(&crafted, &entries);
    assert!(
        matches!(verify(&env, &crafted, None).await, Err(BackupError::MissingEntry(e)) if e == "manifest.sha256")
    );

    // Entries after the manifest, and a duplicated entry.
    let mut entries = original.clone();
    entries.push(RawEntry::file("roots/workspaces/late.txt", "late"));
    pack(&crafted, &entries);
    assert!(matches!(
        verify(&env, &crafted, None).await,
        Err(BackupError::Corrupt(_))
    ));
    let mut entries = original.clone();
    let duplicate = entries[1].clone();
    entries.insert(1, duplicate);
    pack(&crafted, &entries);
    assert!(
        matches!(verify(&env, &crafted, None).await, Err(BackupError::Corrupt(m)) if m.contains("duplicate"))
    );
    db.close().await;
}

#[tokio::test]
async fn bad_manifests_are_rejected() {
    let env = Env::new();
    let (db, _service, report) = make_backup(&env, None).await;
    let original = unpack(&report.path);
    let crafted = env.dir.path().join("crafted.aaibak");

    // Each edit keeps the manifest digest correct, so only the manifest's own checks can catch it.
    type Edit = Box<dyn Fn(&mut serde_json::Value)>;
    let bad_manifest: Vec<(&str, Edit)> = vec![
        (
            "wrong format name",
            Box::new(|m| m["format"] = "something.else".into()),
        ),
        (
            "total does not add up",
            Box::new(|m| m["total_bytes"] = 1.into()),
        ),
        (
            "missing required field",
            Box::new(|m| {
                m.as_object_mut().unwrap().remove("database");
            }),
        ),
        ("wrong type", Box::new(|m| m["files"] = "none".into())),
        (
            "claims to be encrypted",
            Box::new(|m| m["encrypted"] = true.into()),
        ),
        (
            "root totals wrong",
            Box::new(|m| m["roots"][0]["file_count"] = 99.into()),
        ),
        (
            "traversal in an empty dir",
            Box::new(|m| m["empty_dirs"] = serde_json::json!(["roots/workspaces/../../evil"])),
        ),
        (
            "database entry renamed",
            Box::new(|m| m["database"]["path"] = "db/other.db".into()),
        ),
    ];
    for (name, edit) in bad_manifest {
        let mut entries = original.clone();
        edit_manifest(&mut entries, edit);
        pack(&crafted, &entries);
        let result = verify(&env, &crafted, None).await;
        assert!(
            matches!(
                result,
                Err(BackupError::BadManifest(_) | BackupError::UnsafeEntry { .. })
            ),
            "{name}: {result:?}"
        );
    }

    // Not JSON at all (with a matching digest).
    let mut entries = original.clone();
    let position = entries
        .iter()
        .position(|e| e.name == b"manifest.json")
        .unwrap();
    entries[position].data = b"{ this is not json".to_vec();
    let digest = format!("{}\n", sha256_hex(&entries[position].data));
    entries
        .iter_mut()
        .find(|e| e.name == b"manifest.sha256")
        .unwrap()
        .data = digest.into_bytes();
    pack(&crafted, &entries);
    assert!(matches!(
        verify(&env, &crafted, None).await,
        Err(BackupError::BadManifest(_))
    ));

    // A future format version is its own error.
    let mut entries = original.clone();
    edit_manifest(&mut entries, |m| m["format_version"] = 99.into());
    pack(&crafted, &entries);
    assert!(matches!(
        verify(&env, &crafted, None).await,
        Err(BackupError::UnsupportedFormat { found: 99, .. })
    ));

    // A manifest that lies about the database's content (row counts, schema list).
    let mut entries = original.clone();
    edit_manifest(&mut entries, |m| m["row_counts"]["companies"] = 7.into());
    pack(&crafted, &entries);
    assert!(matches!(
        verify(&env, &crafted, None).await,
        Err(BackupError::DatabaseCheckFailed(_))
    ));
    let mut entries = original.clone();
    edit_manifest(&mut entries, |m| {
        m["schema"].as_array_mut().unwrap().pop();
    });
    pack(&crafted, &entries);
    assert!(matches!(
        verify(&env, &crafted, None).await,
        Err(BackupError::DatabaseCheckFailed(_))
    ));

    // Files that are not archives.
    std::fs::write(&crafted, b"").unwrap();
    assert!(matches!(
        verify(&env, &crafted, None).await,
        Err(BackupError::Truncated(_))
    ));
    std::fs::write(&crafted, b"PK\x03\x04 this is a zip file, honest").unwrap();
    assert!(matches!(
        verify(&env, &crafted, None).await,
        Err(BackupError::NotAnArchive(_))
    ));
    assert!(matches!(
        verify(&env, &env.dir.path().join("does-not-exist.aaibak"), None).await,
        Err(BackupError::Io { .. })
    ));
    db.close().await;
}

#[tokio::test]
async fn a_database_copy_that_fails_sqlite_integrity_checks_is_rejected() {
    let env = Env::new();
    let (db, _service, report) = make_backup(&env, None).await;
    let mut entries = unpack(&report.path);
    // Corrupt a b-tree page of the database copy and make the manifest agree
    // with the damaged bytes, so only SQLite's own check can notice.
    let position = entries
        .iter()
        .position(|e| e.name == b"db/americanai.db")
        .unwrap();
    let page_size = 4096;
    for page in 1..6 {
        for byte in &mut entries[position].data[page * page_size..page * page_size + 64] {
            *byte = 0xFF;
        }
    }
    let (size, hash) = (
        entries[position].data.len(),
        sha256_hex(&entries[position].data),
    );
    edit_manifest(&mut entries, |m| {
        m["database"]["size"] = size.into();
        m["database"]["sha256"] = hash.into();
    });
    let crafted = env.dir.path().join("crafted.aaibak");
    pack(&crafted, &entries);
    let result = verify(&env, &crafted, None).await;
    assert!(
        matches!(result, Err(BackupError::DatabaseCheckFailed(_))),
        "{result:?}"
    );
    db.close().await;
}

/// Hostile entries: nothing may be written anywhere, and each is refused.
#[tokio::test]
async fn malicious_archive_entries_are_rejected_and_nothing_is_written() {
    let env = Env::new();
    let (db, service, report) = make_backup(&env, None).await;
    let original = unpack(&report.path);
    let crafted = env.dir.path().join("crafted.aaibak");
    let outside = env.dir.path().join("evil.txt");
    let link = |name: &str, kind: tar::EntryType, target: &str| RawEntry {
        name: name.as_bytes().to_vec(),
        kind,
        data: Vec::new(),
        link: Some(target.as_bytes().to_vec()),
    };
    let absolute_target = outside.to_string_lossy().replace('\\', "/");

    let hostile: Vec<(&str, RawEntry)> = vec![
        (
            "parent traversal",
            RawEntry::file("roots/workspaces/../../../evil.txt", "x"),
        ),
        ("leading parent", RawEntry::file("../evil.txt", "x")),
        ("unix absolute", RawEntry::file("/tmp/evil.txt", "x")),
        (
            "windows absolute",
            RawEntry::file("C:/Windows/Temp/evil.txt", "x"),
        ),
        ("really absolute", RawEntry::file(&absolute_target, "x")),
        (
            "backslash traversal",
            RawEntry::file("roots\\workspaces\\..\\..\\evil.txt", "x"),
        ),
        ("unc path", RawEntry::file("//server/share/evil.txt", "x")),
        (
            "alternate data stream",
            RawEntry::file("roots/workspaces/file.txt:hidden", "x"),
        ),
        ("device name", RawEntry::file("roots/workspaces/NUL", "x")),
        (
            "device name with extension",
            RawEntry::file("roots/workspaces/sub/com1.txt", "x"),
        ),
        (
            "dot component",
            RawEntry::file("roots/workspaces/./evil.txt", "x"),
        ),
        (
            "trailing dot",
            RawEntry::file("roots/workspaces/evil.", "x"),
        ),
        (
            "control character",
            RawEntry::file("roots/workspaces/ev\u{7}il.txt", "x"),
        ),
        (
            "symlink",
            link(
                "roots/workspaces/link",
                tar::EntryType::Symlink,
                "../../evil.txt",
            ),
        ),
        (
            "hard link",
            link(
                "roots/workspaces/hard",
                tar::EntryType::Link,
                "db/americanai.db",
            ),
        ),
        (
            "directory",
            link("roots/workspaces/dir", tar::EntryType::Directory, ""),
        ),
        (
            "character device",
            link("roots/workspaces/dev", tar::EntryType::Char, ""),
        ),
        (
            "fifo",
            link("roots/workspaces/fifo", tar::EntryType::Fifo, ""),
        ),
    ];
    let live_before = (
        dump(db.pool(), BACKUP_TABLES).await,
        read_tree(&env.data_dir()),
    );
    for (name, entry) in hostile {
        let mut entries = original.clone();
        entries.insert(1, entry);
        pack(&crafted, &entries);

        let result = verify(&env, &crafted, None).await;
        assert!(
            matches!(result, Err(BackupError::UnsafeEntry { .. })),
            "{name}: verify returned {result:?}"
        );
        // The restore path refuses it at the planning stage already.
        let plan = service.plan_restore(&crafted, None, &Control::new()).await;
        assert!(
            matches!(plan, Err(BackupError::UnsafeEntry { .. })),
            "{name}: plan_restore returned {plan:?}"
        );

        assert!(!outside.exists(), "{name}: wrote outside the staging area");
        assert!(
            !env.dir.path().join("data").join("evil.txt").exists(),
            "{name}"
        );
        assert!(
            !env.data_dir().join(".aai-restore").exists(),
            "{name}: staging data left behind"
        );
        assert!(service.pending_restore().unwrap().is_none(), "{name}");
    }
    // A name that is not valid UTF-8.
    let mut entries = original.clone();
    entries.insert(
        1,
        RawEntry {
            name: b"roots/workspaces/\xff\xfe.txt".to_vec(),
            kind: tar::EntryType::Regular,
            data: vec![1],
            link: None,
        },
    );
    pack(&crafted, &entries);
    assert!(matches!(
        verify(&env, &crafted, None).await,
        Err(BackupError::UnsafeEntry { .. })
    ));

    let scratch_left: Vec<PathBuf> = std::fs::read_dir(env.dir.path().join("scratch"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(
        scratch_left.is_empty(),
        "verification scratch copies are removed: {scratch_left:?}"
    );
    assert_eq!(
        (
            dump(db.pool(), BACKUP_TABLES).await,
            read_tree(&env.data_dir())
        ),
        live_before,
        "live data untouched"
    );
    db.close().await;
}

#[tokio::test]
async fn decompression_limits_are_enforced() {
    let env = Env::new();
    let (db, _service, report) = make_backup(&env, None).await;
    let scratch = env.dir.path().join("scratch");
    let check = |limits: Limits| {
        let (archive, scratch) = (report.path.clone(), scratch.clone());
        async move { verify_archive(&archive, None, &scratch, &limits, &Control::new()).await }
    };
    assert!(check(Limits::default()).await.is_ok());
    assert!(matches!(
        check(Limits {
            max_total_bytes: 64 * 1024,
            ..Limits::default()
        })
        .await,
        Err(BackupError::LimitExceeded(_))
    ));
    assert!(matches!(
        check(Limits {
            max_file_bytes: 1024 * 1024,
            ..Limits::default()
        })
        .await,
        Err(BackupError::LimitExceeded(_))
    ));
    assert!(matches!(
        check(Limits {
            max_entries: 3,
            ..Limits::default()
        })
        .await,
        Err(BackupError::LimitExceeded(_))
    ));

    // A "bomb": a tiny file that expands enormously is cut off at the limit, not written out.
    let bomb = env.dir.path().join("bomb.aaibak");
    pack(
        &bomb,
        &[RawEntry::file(
            "db/americanai.db",
            vec![0u8; 64 * 1024 * 1024],
        )],
    );
    assert!(
        std::fs::metadata(&bomb).unwrap().len() < 200 * 1024,
        "the bomb is small on disk"
    );
    let result = verify_archive(
        &bomb,
        None,
        &scratch,
        &Limits {
            max_total_bytes: 8 * 1024 * 1024,
            ..Limits::default()
        },
        &Control::new(),
    )
    .await;
    assert!(
        matches!(result, Err(BackupError::LimitExceeded(_))),
        "{result:?}"
    );
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
    db.close().await;
}

#[tokio::test]
async fn encrypted_archives_distinguish_wrong_passphrase_from_tampering() {
    let env = Env::new();
    std::fs::create_dir_all(env.workspaces()).unwrap();
    std::fs::write(
        env.workspaces().join("plan.txt"),
        b"PLAINTEXT-MARKER-the-quarterly-plan",
    )
    .unwrap();
    let passphrase = pass("correct horse battery staple");
    let (db, service, report) = make_backup(&env, Some(passphrase.clone())).await;
    assert!(report.encrypted && report.verified);

    let bytes = std::fs::read(&report.path).unwrap();
    assert!(
        bytes.starts_with(b"age-encryption.org/v1\n"),
        "a standard age file"
    );
    for needle in [
        &b"PLAINTEXT-MARKER"[..],
        b"SQLite format 3",
        b"manifest.json",
        b"americanai.db",
        b"Acme",
    ] {
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle),
            "{:?} is visible in the encrypted archive",
            String::from_utf8_lossy(needle)
        );
    }
    // The plain-text descriptor reveals identity and size only - no file names, no references.
    let descriptor = std::fs::read_to_string(&report.descriptor_path).unwrap();
    assert!(descriptor.contains("\"encrypted\": true"));
    assert!(!descriptor.contains("plan.txt") && !descriptor.contains("roots/"));

    // Right passphrase.
    let verified = verify(&env, &report.path, Some(&passphrase)).await.unwrap();
    assert!(verified.encrypted && verified.manifest.encrypted);
    assert_eq!(verified.compatibility, SchemaCompatibility::Same);

    // No passphrase, wrong passphrase: two distinct, specific errors.
    assert!(matches!(
        verify(&env, &report.path, None).await,
        Err(BackupError::PassphraseRequired)
    ));
    assert!(matches!(
        verify(
            &env,
            &report.path,
            Some(&pass("incorrect horse battery staple"))
        )
        .await,
        Err(BackupError::WrongPassphrase)
    ));

    // Tampering with the encrypted payload: a different error from a wrong passphrase.
    let damaged = env.dir.path().join("tampered.aaibak");
    let header_end = bytes.windows(4).position(|w| w == b"\n---").unwrap() + 80;
    for position in [header_end + 100, bytes.len() / 2, bytes.len() - 20] {
        let mut copy = bytes.clone();
        copy[position] ^= 0x01;
        std::fs::write(&damaged, &copy).unwrap();
        let result = verify(&env, &damaged, Some(&passphrase)).await;
        assert!(
            matches!(result, Err(BackupError::Tampered(_))),
            "byte {position}: {result:?}"
        );
    }
    // Truncation and appended data are authentication failures too.
    std::fs::write(&damaged, &bytes[..bytes.len() - 100]).unwrap();
    assert!(matches!(
        verify(&env, &damaged, Some(&passphrase)).await,
        Err(BackupError::Tampered(_) | BackupError::Truncated(_))
    ));
    let mut extended = bytes.clone();
    extended.extend_from_slice(b"appended");
    std::fs::write(&damaged, &extended).unwrap();
    assert!(matches!(
        verify(&env, &damaged, Some(&passphrase)).await,
        Err(BackupError::Tampered(_))
    ));
    // Damage to the header's authentication code.
    let mac_line = bytes.windows(4).position(|w| w == b"\n---").unwrap() + 10;
    let mut copy = bytes.clone();
    copy[mac_line] = if copy[mac_line] == b'A' { b'B' } else { b'A' };
    std::fs::write(&damaged, &copy).unwrap();
    let result = verify(&env, &damaged, Some(&passphrase)).await;
    assert!(
        matches!(result, Err(BackupError::Tampered(_))),
        "{result:?}"
    );
    // No flipped byte anywhere verifies.
    for position in (0..bytes.len()).step_by((bytes.len() / 60).max(1)) {
        let mut copy = bytes.clone();
        copy[position] ^= 0x40;
        std::fs::write(&damaged, &copy).unwrap();
        assert!(
            verify(&env, &damaged, Some(&passphrase)).await.is_err(),
            "flipping byte {position} went unnoticed"
        );
    }

    // An encrypted archive restores like any other, given the passphrase.
    assert!(matches!(
        service
            .plan_restore(&report.path, None, &Control::new())
            .await,
        Err(BackupError::PassphraseRequired)
    ));
    let plan = service
        .plan_restore(&report.path, Some(&passphrase), &Control::new())
        .await
        .unwrap();
    assert!(plan.description.encrypted);
    let wrong = service
        .stage_restore(
            &plan.confirmation_token,
            Some(&pass("incorrect horse battery staple")),
            StageOptions::default(),
            &Control::new(),
        )
        .await;
    assert!(matches!(wrong, Err(BackupError::WrongPassphrase)));
    assert!(service.pending_restore().unwrap().is_none());
    let plan = service
        .plan_restore(&report.path, Some(&passphrase), &Control::new())
        .await
        .unwrap();
    let staged = service
        .stage_restore(
            &plan.confirmation_token,
            Some(&passphrase),
            StageOptions::default(),
            &Control::new(),
        )
        .await
        .unwrap();
    assert_eq!(staged.will_replace[0], "database");
    service.cancel_staged_restore().await.unwrap();

    // Weak passphrases cannot be used to create an archive.
    let mut weak = BackupOptions::new(BackupKind::Manual, &env.backups);
    weak.passphrase = Some(pass("short"));
    assert!(matches!(
        service.create_backup(weak, &Control::new()).await,
        Err(BackupError::Invalid(_))
    ));
    db.close().await;
}

/// The stand-in for the OS credential store: the only place a secret value lives.
#[derive(Default)]
struct FakeSecretStore(HashMap<String, String>);

#[tokio::test]
async fn secret_values_never_appear_in_an_archive_and_references_are_listed() {
    const API_KEY: &str = "sk-ant-api03-THIS-IS-THE-SECRET-VALUE-0123456789abcdefghij";
    const GIT_TOKEN: &str = "ghp_THISISTHEGITTOKENSECRET0123456789abcd";
    let env = Env::new();
    env.write_files();
    let db = env.open_db().await;
    seed_company(db.pool(), "Acme").await;

    // Connect accounts the way the gateway does: the value goes to the
    // credential store, the database gets only the reference.
    let mut secrets = FakeSecretStore::default();
    let account = new_id();
    let account_ref = format!("account:{account}");
    secrets.0.insert(account_ref.clone(), API_KEY.to_string());
    sqlx::query("INSERT INTO provider_accounts (id, provider, display_name, auth_method, secret_ref, created_at, updated_at) VALUES (?, 'anthropic', 'Work account', 'api_key', ?, ?, ?)")
        .bind(&account).bind(&account_ref).bind(T).bind(T).execute(db.pool()).await.unwrap();
    let git_account = new_id();
    let git_ref = format!("git:{git_account}");
    secrets.0.insert(git_ref.clone(), GIT_TOKEN.to_string());
    sqlx::query("INSERT INTO git_accounts (id, provider, display_name, auth_kind, token_ref, created_at, updated_at) VALUES (?, 'github', 'Org GitHub', 'personal_access_token', ?, ?, ?)")
        .bind(&git_account).bind(&git_ref).bind(T).bind(T).execute(db.pool()).await.unwrap();

    let service = env.service(&db);
    let report = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await
        .unwrap();

    // Neither the archive file, nor its decompressed content, nor the descriptor contains a secret value.
    let raw = std::fs::read(&report.path).unwrap();
    let decompressed = gunzip(&report.path);
    let descriptor = std::fs::read(&report.descriptor_path).unwrap();
    assert!(
        decompressed.windows(15).any(|w| w == b"SQLite format 3"),
        "the scan really looks at the database bytes"
    );
    for (reference, value) in &secrets.0 {
        for (what, haystack) in [
            ("archive", &raw),
            ("decompressed archive", &decompressed),
            ("descriptor", &descriptor),
        ] {
            assert!(
                !haystack.windows(value.len()).any(|w| w == value.as_bytes()),
                "the secret for {reference} appears in the {what}"
            );
        }
        assert!(
            decompressed
                .windows(reference.len())
                .any(|w| w == reference.as_bytes()),
            "the reference {reference} is in the backup"
        );
    }
    assert!(
        report.secret_findings.is_empty(),
        "{:?}",
        report.secret_findings
    );

    // The manifest names exactly which credentials must be re-entered after a restore elsewhere.
    let verified = service
        .verify(&report.path, None, &Control::new())
        .await
        .unwrap();
    let refs = &verified.manifest.secret_refs;
    assert_eq!(refs.len(), 2);
    let work = refs.iter().find(|r| r.reference == account_ref).unwrap();
    assert_eq!(
        (
            work.source.as_str(),
            work.owner_id.as_deref(),
            work.label.as_deref(),
            work.provider.as_deref()
        ),
        (
            "provider_accounts.secret_ref",
            Some(account.as_str()),
            Some("Work account"),
            Some("anthropic")
        )
    );
    let git = refs.iter().find(|r| r.reference == git_ref).unwrap();
    assert_eq!(
        (git.source.as_str(), git.label.as_deref()),
        ("git_accounts.token_ref", Some("Org GitHub"))
    );
    assert_eq!(report.secret_refs, *refs);
    // ...and so does the restore plan, before anything is replaced.
    let plan = service
        .plan_restore(&report.path, None, &Control::new())
        .await
        .unwrap();
    assert_eq!(plan.description.secret_refs, *refs);
    assert!(
        plan.description
            .warnings
            .iter()
            .any(|w| w.contains("credential"))
    );

    // Defensive warning: someone pasted a key into ordinary text. It IS then
    // part of the backup, and the report says so (without repeating the value).
    sqlx::query("UPDATE tasks SET description = ? WHERE id = (SELECT id FROM tasks LIMIT 1)")
        .bind(format!("use {API_KEY} to call the API"))
        .execute(db.pool())
        .await
        .unwrap();
    let report = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.secret_findings.len(), 1);
    let finding = &report.secret_findings[0];
    assert_eq!(
        (
            finding.table.as_str(),
            finding.column.as_str(),
            finding.detector.as_str(),
            finding.rows
        ),
        ("tasks", "description", "anthropic_api_key", 1)
    );
    let warning = report
        .warnings
        .iter()
        .find(|w| w.contains("looks like a credential"))
        .expect("a warning is reported");
    assert!(warning.contains("tasks.description") && !warning.contains("THIS-IS-THE-SECRET"));
    let summary = serde_json::to_string(&service.history(1).await.unwrap()[0].summary).unwrap();
    assert!(summary.contains("looks like a credential") && !summary.contains(API_KEY));
    for entry in service.log(20).await.unwrap() {
        assert!(
            !serde_json::to_string(&entry.payload)
                .unwrap()
                .contains(API_KEY)
                && !entry.summary.contains(API_KEY)
        );
    }
    db.close().await;
}
