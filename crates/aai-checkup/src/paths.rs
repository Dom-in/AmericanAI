//! Recognising folder grants that cover far more than a project: a whole
//! drive, the folder of all user profiles, or a user's profile (or anything
//! above it). Pure string logic; nothing on disk is touched, so a grant is
//! judged the same whether or not the folder exists on this machine.

use std::path::Path;

/// Why a folder is too broad to grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BroadRoot {
    /// `C:\`, `D:`, `/`, `\\server\share`.
    WholeDrive,
    /// `C:\Users`, `/home`, `/Users`: every user's files.
    AllUserProfiles,
    /// A user profile, `~`, `%USERPROFILE%`, or the owner's own home folder.
    UserProfile,
    /// A folder that contains the owner's home folder (so it covers it).
    ContainsUserProfile,
}

impl BroadRoot {
    pub fn describe(self) -> &'static str {
        match self {
            Self::WholeDrive => "a whole drive",
            Self::AllUserProfiles => "the folder holding every user's files",
            Self::UserProfile => "a user's entire profile folder",
            Self::ContainsUserProfile => "a folder that contains your user profile",
        }
    }
}

/// Lower-cased path segments with separators unified and `\\?\` removed.
/// The first segment of a drive path is the drive (`c:`); `unc` marks a share.
fn segments(raw: &str) -> (Vec<String>, bool, bool) {
    let mut s = raw.trim().replace('\\', "/");
    for prefix in ["//?/unc/", "//?/UNC/"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = format!("//{rest}");
        }
    }
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    let unc = s.starts_with("//");
    let absolute = s.starts_with('/');
    let segs: Vec<String> = s
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .map(|p| p.to_lowercase())
        .collect();
    (segs, absolute, unc)
}

fn is_drive(seg: &str) -> bool {
    seg.len() == 2 && seg.ends_with(':') && seg.as_bytes()[0].is_ascii_alphabetic()
}

/// Whether granting `raw` would cover a whole drive or a user profile.
/// `home` is the owner's home folder when known; relative labels (such as
/// `workspace/docs`) are never broad.
pub fn broad_root(raw: &str, home: Option<&Path>) -> Option<BroadRoot> {
    let lowered = raw.trim().to_lowercase();
    if matches!(
        lowered.as_str(),
        "~" | "~/" | "~\\" | "%userprofile%" | "$home" | "${home}" | "$env:userprofile"
    ) {
        return Some(BroadRoot::UserProfile);
    }
    let (segs, absolute, unc) = segments(raw);

    if unc {
        // \\server\share is the root of a network drive.
        return (segs.len() <= 2).then_some(BroadRoot::WholeDrive);
    }
    let rest: &[String] = match segs.first() {
        Some(first) if is_drive(first) => &segs[1..],
        _ if absolute => &segs[..],
        _ => return None,
    };
    match rest {
        [] => return Some(BroadRoot::WholeDrive),
        [users] if users == "users" || users == "home" => {
            return Some(BroadRoot::AllUserProfiles);
        }
        [users, _] if users == "users" || users == "home" => {
            return Some(BroadRoot::UserProfile);
        }
        _ => {}
    }
    if let Some(home) = home.and_then(|h| h.to_str()) {
        let (home_segs, _, _) = segments(home);
        if !home_segs.is_empty() && home_segs.starts_with(&segs) {
            return Some(if home_segs.len() == segs.len() {
                BroadRoot::UserProfile
            } else {
                BroadRoot::ContainsUserProfile
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn b(p: &str) -> Option<BroadRoot> {
        broad_root(p, None)
    }

    #[test]
    fn drive_roots_are_broad() {
        for p in [
            "C:\\",
            "c:",
            "D:/",
            "/",
            "\\\\?\\C:\\",
            "\\\\server\\share",
            "//nas/data/",
        ] {
            assert_eq!(b(p), Some(BroadRoot::WholeDrive), "{p}");
        }
    }

    #[test]
    fn profiles_are_broad() {
        assert_eq!(b("C:\\Users"), Some(BroadRoot::AllUserProfiles));
        assert_eq!(b("/home/"), Some(BroadRoot::AllUserProfiles));
        assert_eq!(b("C:\\Users\\Alice"), Some(BroadRoot::UserProfile));
        assert_eq!(b("/Users/alice"), Some(BroadRoot::UserProfile));
        assert_eq!(b("~"), Some(BroadRoot::UserProfile));
        assert_eq!(b("%USERPROFILE%"), Some(BroadRoot::UserProfile));
    }

    #[test]
    fn project_folders_and_labels_are_not_broad() {
        for p in [
            "C:\\Users\\Alice\\Projects\\site",
            "D:\\work\\inbox",
            "/srv/drop",
            "workspace",
            "workspace/docs",
            "\\\\server\\share\\team\\drop",
            "",
        ] {
            assert_eq!(b(p), None, "{p}");
        }
    }

    #[test]
    fn the_owners_home_and_its_parents_are_broad() {
        let home = PathBuf::from("E:\\Profiles\\owner");
        assert_eq!(
            broad_root("e:/profiles/owner/", Some(&home)),
            Some(BroadRoot::UserProfile)
        );
        assert_eq!(
            broad_root("E:\\Profiles", Some(&home)),
            Some(BroadRoot::ContainsUserProfile)
        );
        assert_eq!(broad_root("E:\\Profiles\\owner\\code", Some(&home)), None);
        assert_eq!(broad_root("E:\\Other", Some(&home)), None);
    }
}
