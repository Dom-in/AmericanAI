//! Shared fixtures for the integration tests.
#![allow(dead_code)]

pub mod learned;

use aai_core::EventBus;
use aai_skills::{Approval, PackageVersion, Permissions, Scope, SkillRef, SkillService};
use aai_storage::Db;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

pub struct Env {
    pub svc: SkillService,
    pub db: Db,
    pub bus: EventBus,
    /// Holds the data directory and any fixture folders.
    pub tmp: TempDir,
}

impl Env {
    /// A scratch area for building fixture packages, outside the service's data directory.
    pub fn fixtures(&self) -> PathBuf {
        let dir = self.tmp.path().join("fixtures");
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn data_dir(&self) -> PathBuf {
        self.tmp.path().join("data")
    }
}

pub async fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(256);
    let svc = SkillService::new(db.clone(), bus.clone(), tmp.path().join("data")).unwrap();
    Env { svc, db, bus, tmp }
}

pub fn skill_md(name: &str, description: &str, extra_frontmatter: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n{extra_frontmatter}---\n\n{body}\n")
}

/// Write a bare skill folder `<parent>/<name>/SKILL.md` and return its path.
pub fn write_skill(
    parent: &Path,
    name: &str,
    description: &str,
    extra_frontmatter: &str,
    body: &str,
) -> PathBuf {
    let dir = parent.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        skill_md(name, description, extra_frontmatter, body),
    )
    .unwrap();
    dir
}

pub fn write_file(root: &Path, relative: &str, content: impl AsRef<[u8]>) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

pub struct PackageSpec<'a> {
    pub id: &'a str,
    pub version: &'a str,
    pub publisher: &'a str,
    /// `(skill name, allowed-tools value or "", body)`
    pub skills: &'a [(&'a str, &'a str, &'a str)],
    /// Raw TOML appended after `[contents]`'s skills line (more content lists).
    pub contents_extra: &'a str,
    /// Raw TOML for the `[permissions]` table body.
    pub permissions: &'a str,
}

impl Default for PackageSpec<'_> {
    fn default() -> Self {
        Self {
            id: "acme.tools",
            version: "1.0.0",
            publisher: "Acme Ltd",
            skills: &[("review", "", "Review things carefully.")],
            contents_extra: "",
            permissions: "",
        }
    }
}

/// Write a manifest package into `<parent>/<dir_name>` and return its path.
pub fn write_package(parent: &Path, dir_name: &str, spec: &PackageSpec<'_>) -> PathBuf {
    let dir = parent.join(dir_name);
    fs::create_dir_all(&dir).unwrap();
    let mut skill_paths = Vec::new();
    for (name, tools, body) in spec.skills {
        let extra = if tools.is_empty() {
            String::new()
        } else {
            format!("allowed-tools: {tools}\n")
        };
        write_skill(
            &dir.join("skills"),
            name,
            &format!("Use when you need to {name}."),
            &extra,
            body,
        );
        skill_paths.push(format!("\"skills/{name}\""));
    }
    let manifest = format!(
        "format = 1\nid = \"{}\"\nname = \"Package {}\"\nversion = \"{}\"\npublisher = \"{}\"\nlicense = \"MIT\"\ndescription = \"A test package.\"\n\n[contents]\nskills = [{}]\n{}\n[permissions]\n{}\n",
        spec.id,
        spec.id,
        spec.version,
        spec.publisher,
        skill_paths.join(", "),
        spec.contents_extra,
        spec.permissions
    );
    fs::write(dir.join("aai-package.toml"), manifest).unwrap();
    dir
}

/// Zip a folder's files (relative paths, forward slashes), plus optional extra raw entries.
pub fn zip_folder(folder: &Path, zip_path: &Path, extra: &[(&str, &[u8])]) {
    use zip::write::SimpleFileOptions;
    let mut w = zip::ZipWriter::new(fs::File::create(zip_path).unwrap());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.push(p.strip_prefix(root).unwrap().to_path_buf());
            }
        }
    }
    let mut files = Vec::new();
    walk(folder, folder, &mut files);
    files.sort();
    for rel in files {
        let name = rel.to_string_lossy().replace('\\', "/");
        w.start_file(name, options).unwrap();
        w.write_all(&fs::read(folder.join(&rel)).unwrap()).unwrap();
    }
    for (name, body) in extra {
        w.start_file(*name, options).unwrap();
        w.write_all(body).unwrap();
    }
    w.finish().unwrap();
}

/// Approve a pending version, granting everything it requested and acknowledging findings.
pub async fn approve_all(svc: &SkillService, v: &PackageVersion) -> PackageVersion {
    svc.approve(
        &v.package_id,
        &v.version,
        Approval {
            content_hash: v.content_hash.clone(),
            granted: v.requested.clone(),
            approved_by: "tester".into(),
            acknowledge_findings: true,
        },
    )
    .await
    .unwrap()
}

pub fn approval(v: &PackageVersion, granted: Permissions) -> Approval {
    Approval {
        content_hash: v.content_hash.clone(),
        granted,
        approved_by: "tester".into(),
        acknowledge_findings: true,
    }
}

/// Stage a folder, approve it fully and enable all its skills globally.
pub async fn install(svc: &SkillService, folder: &Path) -> PackageVersion {
    let staged = svc.stage_folder(folder).await.unwrap();
    let approved = approve_all(svc, &staged).await;
    for s in svc
        .skills_in_version(&approved.package_id, &approved.version)
        .await
        .unwrap()
    {
        svc.assign(&s.skill, &Scope::Global, true).await.unwrap();
    }
    approved
}

pub fn skill(package: &str, name: &str) -> SkillRef {
    SkillRef::new(package, name)
}

/// Absolute directory of an installed package version.
pub fn installed_dir(env: &Env, package: &str, version: &str) -> PathBuf {
    env.data_dir().join("packages").join(package).join(version)
}
