//! What changes between an installed version and a new one.

use super::*;

pub(super) fn listing_diff(old: &[String], new: &[String]) -> (Vec<String>, Vec<String>) {
    let old_set: BTreeSet<&String> = old.iter().collect();
    let new_set: BTreeSet<&String> = new.iter().collect();
    (
        new_set.difference(&old_set).map(|s| (*s).clone()).collect(),
        old_set.difference(&new_set).map(|s| (*s).clone()).collect(),
    )
}

/// What changes if `new` replaces the installed `old`.
pub(crate) fn compute_diff(
    old: &PackageVersion,
    old_skills: &[SkillInfo],
    new: &PackageVersion,
    new_skills: &[SkillInfo],
) -> PackageDiff {
    let old_files: BTreeMap<&str, &str> = old
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.as_str()))
        .collect();
    let new_files: BTreeMap<&str, &str> = new
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.as_str()))
        .collect();
    let files_added: Vec<String> = new_files
        .keys()
        .filter(|p| !old_files.contains_key(*p))
        .map(|p| p.to_string())
        .collect();
    let files_removed: Vec<String> = old_files
        .keys()
        .filter(|p| !new_files.contains_key(*p))
        .map(|p| p.to_string())
        .collect();
    let files_changed: Vec<String> = new_files
        .iter()
        .filter(|(p, h)| old_files.get(*p).is_some_and(|old| old != *h))
        .map(|(p, _)| p.to_string())
        .collect();
    let names = |s: &[SkillInfo]| s.iter().map(|i| i.skill.name.clone()).collect::<Vec<_>>();
    let (skills_added, skills_removed) = listing_diff(&names(old_skills), &names(new_skills));
    let permissions_added = new.requested.minus(&old.requested);
    let hosts = |s: &[SkillInfo]| -> BTreeSet<String> {
        s.iter()
            .flat_map(|i| crate::market::skill_network_hosts(&i.metadata))
            .collect()
    };
    let old_hosts = hosts(old_skills);
    let skill_hosts_added: Vec<String> = hosts(new_skills)
        .into_iter()
        .filter(|h| !old_hosts.contains(h))
        .collect();
    let permissions_removed = old.requested.minus(&new.requested);
    let downgrade = match (Version::parse(&old.version), Version::parse(&new.version)) {
        (Ok(o), Ok(n)) => n.cmp_precedence(&o) == std::cmp::Ordering::Less,
        _ => false,
    };
    let publisher_changed = (old.manifest.publisher != new.manifest.publisher).then(|| {
        (
            old.manifest.publisher.clone(),
            new.manifest.publisher.clone(),
        )
    });
    let signing_key_changed = (old.signature.public_key != new.signature.public_key).then(|| {
        (
            old.signature.public_key.clone(),
            new.signature.public_key.clone(),
        )
    });

    let mut parts = vec![format!(
        "{} -> {}{}: {} file(s) added, {} removed, {} changed",
        old.version,
        new.version,
        if downgrade { " (DOWNGRADE)" } else { "" },
        files_added.len(),
        files_removed.len(),
        files_changed.len()
    )];
    if !skills_added.is_empty() {
        parts.push(format!("new skills: {}", skills_added.join(", ")));
    }
    if !skills_removed.is_empty() {
        parts.push(format!("removed skills: {}", skills_removed.join(", ")));
    }
    if permissions_added.is_empty() {
        parts.push("no new permissions requested".to_string());
    } else {
        parts.push(format!(
            "NEW PERMISSIONS REQUESTED: {}",
            permissions_added.describe()
        ));
    }
    if !skill_hosts_added.is_empty() {
        parts.push(format!(
            "NEW NETWORK HOSTS NAMED BY SKILLS: {}",
            skill_hosts_added.join(", ")
        ));
    }
    if !permissions_removed.is_empty() {
        parts.push(format!(
            "no longer requested: {}",
            permissions_removed.describe()
        ));
    }
    if let Some((before, after)) = &publisher_changed {
        parts.push(format!(
            "PUBLISHER NAME CHANGED from {before:?} to {after:?}"
        ));
    }
    if signing_key_changed.is_some() {
        parts.push("SIGNING KEY CHANGED (or a signature was added or removed)".to_string());
    }
    PackageDiff {
        from_version: old.version.clone(),
        to_version: new.version.clone(),
        downgrade,
        files_added,
        files_removed,
        files_changed,
        skills_added,
        skills_removed,
        permissions_added,
        permissions_removed,
        skill_hosts_added,
        publisher_changed,
        signing_key_changed,
        summary: parts.join("; "),
    }
}
