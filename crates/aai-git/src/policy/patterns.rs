//! Glob helpers with gitignore-like conveniences.

use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};

/// Normalise a repository path for matching: forward slashes, no leading `./`.
pub(crate) fn norm_path(p: &str) -> String {
    let p = p.replace('\\', "/");
    p.trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn glob(pattern: &str, literal_separator: bool) -> Result<Glob, globset::Error> {
    GlobBuilder::new(pattern)
        .literal_separator(literal_separator)
        .backslash_escape(true)
        .build()
}

fn build(globs: Vec<Glob>, errors: &mut Vec<String>) -> GlobSet {
    let mut b = GlobSetBuilder::new();
    for g in globs {
        b.add(g);
    }
    match b.build() {
        Ok(set) => set,
        Err(e) => {
            errors.push(format!("glob set: {e}"));
            GlobSet::empty()
        }
    }
}

/// Matches repository paths against a list of globs.
///
/// - `*` does not cross `/`; `**` does.
/// - A pattern without `/` matches at any depth (`*.pem` ≡ `**/*.pem`).
/// - A pattern also matches everything beneath it (`secrets` ≡ `secrets/**`),
///   and a trailing `/` is allowed.
pub(crate) struct PathMatcher {
    set: GlobSet,
    empty: bool,
}

impl PathMatcher {
    pub fn new(patterns: &[String], errors: &mut Vec<String>) -> Self {
        let mut globs = Vec::new();
        for raw in patterns {
            let mut p = norm_path(raw.trim());
            while p.ends_with('/') {
                p.pop();
            }
            if p.is_empty() {
                errors.push(format!("empty path pattern {raw:?}"));
                continue;
            }
            if !p.contains('/') {
                p = format!("**/{p}");
            }
            let under = if p.ends_with("/**") {
                None
            } else {
                Some(format!("{p}/**"))
            };
            for candidate in std::iter::once(p).chain(under) {
                match glob(&candidate, true) {
                    Ok(g) => globs.push(g),
                    Err(e) => errors.push(format!("path pattern {raw:?}: {e}")),
                }
            }
        }
        Self {
            empty: globs.is_empty(),
            set: build(globs, errors),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.empty
    }

    pub fn is_match(&self, path: &str) -> bool {
        self.set.is_match(norm_path(path))
    }
}

/// Matches a single name (file name, package name) against globs; `*` matches anything.
pub(crate) struct NameMatcher {
    set: GlobSet,
}

impl NameMatcher {
    pub fn new(patterns: &[String], what: &str, errors: &mut Vec<String>) -> Self {
        let mut globs = Vec::new();
        for raw in patterns {
            match glob(raw.trim(), false) {
                Ok(g) => globs.push(g),
                Err(e) => errors.push(format!("{what} pattern {raw:?}: {e}")),
            }
        }
        Self {
            set: build(globs, errors),
        }
    }

    pub fn is_match(&self, name: &str) -> bool {
        self.set.is_match(name)
    }
}

/// Matches branch names: `main`, `release/*` (one level), `feature/**`.
pub(crate) struct BranchMatcher {
    set: GlobSet,
}

impl BranchMatcher {
    pub fn new(patterns: &[String], errors: &mut Vec<String>) -> Self {
        let mut globs = Vec::new();
        for raw in patterns {
            match glob(raw.trim(), true) {
                Ok(g) => globs.push(g),
                Err(e) => errors.push(format!("branch pattern {raw:?}: {e}")),
            }
        }
        Self {
            set: build(globs, errors),
        }
    }

    pub fn is_match(&self, branch: &str) -> bool {
        self.set.is_match(branch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pm(p: &[&str]) -> PathMatcher {
        let mut e = Vec::new();
        let m = PathMatcher::new(&p.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &mut e);
        assert!(e.is_empty(), "{e:?}");
        m
    }

    #[test]
    fn path_patterns_behave_like_gitignore() {
        let m = pm(&["secrets/", "*.pem", "infra/**/prod.tf", "docs/*.md"]);
        assert!(m.is_match("secrets/a/b.txt"));
        assert!(m.is_match("deep/secrets/x"));
        assert!(m.is_match("certs/server.pem"));
        assert!(m.is_match("server.pem"));
        assert!(m.is_match("infra/a/b/prod.tf"));
        assert!(m.is_match("docs/readme.md"));
        assert!(
            !m.is_match("docs/sub/readme.md"),
            "* must not cross a directory"
        );
        assert!(!m.is_match("src/secretsmanager.rs"));
        assert!(
            m.is_match(".\\secrets\\win.txt"),
            "windows separators are normalised"
        );
    }

    #[test]
    fn invalid_patterns_are_reported() {
        let mut e = Vec::new();
        PathMatcher::new(&["a/[".to_string()], &mut e);
        assert!(!e.is_empty());
    }

    #[test]
    fn branch_globs() {
        let mut e = Vec::new();
        let m = BranchMatcher::new(&["main".into(), "release/*".into()], &mut e);
        assert!(m.is_match("main") && m.is_match("release/1.0"));
        assert!(
            !m.is_match("maintenance")
                && !m.is_match("release/1.0/hotfix")
                && !m.is_match("feature/main")
        );
    }
}
