//! Further accounts of one vendor app, such as work and private.
//!
//! Only for a vendor whose app documents how to keep accounts apart
//! ([`crate::signin::SignInProfile::account_folders`]). Each further account
//! is a spec of its own with a settings folder of its own, handed to the
//! unmodified program in the vendor's documented variable. The program keeps
//! that account's login there; nothing here opens a file in it.
//!
//! * The folder is named after the account's id, never after the name the
//!   owner typed.
//! * A further account whose folder is not known is refused, so its work can
//!   never end up on the app's first account.
//! * All accounts of one app share its concurrency cap: another account is
//!   for keeping things apart, not for doing more at once.

use crate::auth::AuthMode;
use crate::error::{ExtAgentError, ExtResult};
use crate::signin::{SignInProfile, profile_for};
use crate::spec::ExternalAgentSpec;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MARK: &str = "-account-";
pub const MAX_NAME_CHARS: usize = 40;
/// Together with the app's name this fits a spec's display name.
const MAX_NAME_BYTES: usize = 100;

/// The profile of the app `spec` belongs to, for a further account too.
pub fn profile_of(spec: &ExternalAgentSpec) -> Option<&'static SignInProfile> {
    profile_for(spec.account_of.as_deref().unwrap_or(&spec.id))
}

/// A further account of `base`'s app, called `name` by the owner. The caller
/// sets `account_dir` (see [`crate::store::ExtAgentStore::account_dir`]).
pub fn further_account(base: &ExternalAgentSpec, name: &str) -> ExtResult<ExternalAgentSpec> {
    let profile = profile_for(&base.id)
        .filter(|p| p.account_folders.is_some())
        .ok_or_else(|| {
            ExtAgentError::InvalidSpec(format!(
                "{} documents no way to keep several accounts apart",
                base.display_name
            ))
        })?;
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.len() > MAX_NAME_BYTES
        || name.chars().any(char::is_control)
    {
        return Err(ExtAgentError::InvalidSpec(format!(
            "an account name has 1 to {MAX_NAME_CHARS} characters"
        )));
    }
    let mut spec = base.clone();
    spec.id = format!("{}{MARK}{}", base.id, uuid::Uuid::now_v7().simple());
    spec.display_name = format!("{}: {name}", profile.app);
    spec.auth.mode = AuthMode::VendorLogin;
    spec.concurrency_group = Some(base.concurrency_key().to_string());
    spec.account_of = Some(base.id.clone());
    spec.account_dir = None;
    Ok(spec)
}

/// The entry a spec belongs to: the app's own entry for a further account.
pub fn root_of(spec: &ExternalAgentSpec) -> &str {
    spec.account_of.as_deref().unwrap_or(&spec.id)
}

/// The company that makes `spec`'s program, when it can be told for sure:
/// the program is a known vendor CLI by its own name, and the app it is
/// saved as (if any) is that vendor's too. `None` for a program started
/// through another (`npx`, `node`, `cmd /c`, `wsl`), a renamed copy, a
/// custom CLI, or an app and a program that disagree.
pub fn vendor_of(spec: &ExternalAgentSpec) -> Option<&'static str> {
    let vendor = crate::argcheck::vendor_of_program(&spec.executable)?;
    match profile_of(spec) {
        Some(p) if p.vendor != vendor => None,
        _ => Some(vendor),
    }
}

/// `a` and `b` may be the same vendor's: one entry and its further accounts,
/// two entries or two apps of one company, or either one's company cannot be
/// told ([`vendor_of`]). Handing work from one to the other could get around
/// that vendor's limit for one account, so it never happens.
pub fn same_vendor(a: &ExternalAgentSpec, b: &ExternalAgentSpec) -> bool {
    if root_of(a) == root_of(b) {
        return true;
    }
    match (vendor_of(a), vendor_of(b)) {
        (Some(x), Some(y)) => x == y,
        _ => true,
    }
}

/// What the owner called this account.
pub fn name_of(spec: &ExternalAgentSpec) -> Option<&str> {
    let app = profile_for(spec.account_of.as_deref()?)?.app;
    let whole = spec.display_name.as_str();
    Some(
        whole
            .strip_prefix(app)
            .and_then(|r| r.strip_prefix(": "))
            .unwrap_or(whole),
    )
}

fn is_account_id(id: &str, of: &str) -> bool {
    id.strip_prefix(of)
        .and_then(|r| r.strip_prefix(MARK))
        .is_some_and(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The variables, each with its folder, that keep `spec`'s account apart.
/// Empty for the app's first account.
pub(crate) fn folders(spec: &ExternalAgentSpec) -> ExtResult<Vec<(&'static str, PathBuf)>> {
    let refuse = |why: &str| Err(ExtAgentError::InvalidSpec(format!("{}: {why}", spec.id)));
    let Some(of) = &spec.account_of else {
        return match spec.account_dir {
            None => Ok(Vec::new()),
            Some(_) => refuse("only a further account has a folder of its own"),
        };
    };
    let Some(variables) = profile_for(of).and_then(|p| p.account_folders) else {
        return refuse("this app has no documented way to keep accounts apart");
    };
    if !is_account_id(&spec.id, of) || spec.auth.mode != AuthMode::VendorLogin {
        return refuse("not a valid further account");
    }
    match &spec.account_dir {
        Some(dir)
            if dir.is_absolute() && dir.file_name().is_some_and(|n| n == spec.id.as_str()) =>
        {
            Ok(variables
                .iter()
                .map(|(name, sub)| {
                    let folder = if sub.is_empty() {
                        dir.clone()
                    } else {
                        dir.join(sub)
                    };
                    (*name, folder)
                })
                .collect())
        }
        _ => refuse("the folder of this account is not known"),
    }
}

pub(crate) fn check(spec: &ExternalAgentSpec) -> ExtResult<()> {
    folders(spec).map(|_| ())
}

/// The account's folder, for a spec that is a further account.
fn own_folder(spec: &ExternalAgentSpec) -> ExtResult<&Path> {
    check(spec)?;
    spec.account_dir
        .as_deref()
        .ok_or_else(|| ExtAgentError::InvalidSpec(format!("{} has no folder of its own", spec.id)))
}

/// A link or a file where the account's folder should be.
fn plain_folder(dir: &Path) -> ExtResult<bool> {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => Ok(true),
        Ok(_) => Err(ExtAgentError::refused(dir, "it is not an ordinary folder")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(ExtAgentError::io("checking an account's folder", e)),
    }
}

/// Make the account's folder if it is not there.
pub fn create_folder(spec: &ExternalAgentSpec) -> ExtResult<()> {
    let dir = own_folder(spec)?;
    if plain_folder(dir)? {
        return Ok(());
    }
    let mut make = std::fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        make.mode(0o700);
    }
    make.create(dir)
        .map_err(|e| ExtAgentError::io("making an account's folder", e))
}

/// Remove the account's folder, which AmericanAI made. The caller has signed
/// the account out with the vendor's own command first.
pub async fn remove_folder(spec: &ExternalAgentSpec) -> ExtResult<()> {
    let dir = own_folder(spec)?.to_path_buf();
    if !plain_folder(&dir)? {
        return Ok(());
    }
    // On Windows a program that just ended may hold a file for a moment.
    let mut tries = 0;
    loop {
        let path = dir.clone();
        let done = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(path))
            .await
            .map_err(|e| ExtAgentError::ProcessControl(e.to_string()))?;
        match done {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) if tries == 5 => {
                return Err(ExtAgentError::io("removing an account's folder", e));
            }
            Err(_) => tries += 1,
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::build_env;
    use crate::presets;
    use crate::signin::PROFILES;

    fn work() -> ExternalAgentSpec {
        let mut s =
            further_account(&presets::claude_code_subscription(), " Work ../..\\x ").unwrap();
        s.account_dir = Some(std::env::temp_dir().join(&s.id));
        s
    }

    #[test]
    fn further_accounts_and_one_program_are_one_vendor() {
        let claude = presets::claude_code_subscription();
        let mut key = presets::claude_code_api_key();
        key.id = "claude-with-a-key".into();
        assert!(same_vendor(&claude, &work()), "a further account");
        assert!(same_vendor(&work(), &claude));
        assert!(same_vendor(&claude, &key), "the same program with a key");
        let mut renamed = claude.clone();
        renamed.id = "mine".into();
        renamed.executable = r"C:\Tools\CLAUDE.EXE".into();
        assert!(same_vendor(&claude, &renamed), "the same program elsewhere");
        assert!(
            same_vendor(&presets::antigravity(), &presets::gemini_cli()),
            "two apps of one company"
        );
        for other in [presets::copilot_cli(), presets::gemini_cli()] {
            assert!(!same_vendor(&claude, &other), "{}", other.id);
        }
    }

    #[test]
    fn a_vendor_is_known_only_from_its_own_program() {
        let claude = presets::claude_code_subscription();
        assert_eq!(vendor_of(&claude), Some("Anthropic"));
        assert_eq!(vendor_of(&work()), Some("Anthropic"));
        assert_eq!(vendor_of(&presets::antigravity()), Some("Google"));
        assert_eq!(vendor_of(&presets::gemini_cli()), Some("Google"));
        assert_eq!(vendor_of(&presets::copilot_cli()), Some("GitHub"));
        // Started through another program, or renamed: it could be anyone's.
        let wrapped: [(&str, &[&str]); 7] = [
            ("npx", &["@anthropic-ai/claude-code"]),
            (
                "node",
                &[r"C:\npm\node_modules\@anthropic-ai\claude-code\cli.js"],
            ),
            ("cmd", &["/c", "claude"]),
            ("wsl", &["claude"]),
            ("bunx", &["@anthropic-ai/claude-code"]),
            (r"C:\Tools\claude-work.exe", &[]),
            ("my-agent", &[]),
        ];
        for (exe, args) in wrapped {
            let mut s = claude.clone();
            s.id = "mine".into();
            s.executable = exe.into();
            s.args = args.iter().map(|a| a.to_string()).collect();
            assert_eq!(vendor_of(&s), None, "{exe}");
            assert!(
                same_vendor(&s, &presets::copilot_cli()),
                "{exe}: fails closed"
            );
            assert!(same_vendor(&presets::copilot_cli(), &s), "{exe}");
        }
        // An app saved as one vendor's that starts another's program.
        let mut odd = presets::copilot_cli();
        odd.executable = "claude".into();
        assert_eq!(vendor_of(&odd), None);
    }

    #[test]
    fn the_folder_comes_from_the_id_and_the_name_is_only_shown() {
        let s = work();
        s.validate().unwrap();
        assert_eq!(name_of(&s), Some("Work ../..\\x"));
        assert_eq!(s.display_name, "Claude Code: Work ../..\\x");
        assert!(!s.id.contains("ork"), "{}", s.id);
        assert_eq!(s.app_name(), "Claude Code");
        assert_eq!(profile_of(&s).unwrap().agent_id, "claude-code");
        for bad in ["", "  ", "a\nb", &"x".repeat(41)] {
            assert!(further_account(&presets::claude_code_subscription(), bad).is_err());
        }
    }

    #[test]
    fn the_program_gets_the_accounts_own_folders_whatever_it_inherits() {
        let mut s = work();
        s.env_passthrough = vec!["CLAUDE_CONFIG_DIR".into()];
        let parent = |n: &str| (n == "CLAUDE_CONFIG_DIR").then(|| "elsewhere".into());
        let env = build_env(&s, &parent, None).unwrap();
        let of = |n: &str| -> Vec<_> { env.iter().filter(|(k, _)| k == n).collect() };
        let dir = s.account_dir.clone().unwrap();
        assert_eq!(of("CLAUDE_CONFIG_DIR").len(), 1);
        assert_eq!(of("CLAUDE_CONFIG_DIR")[0].1, dir.as_os_str());
        assert_eq!(
            of("ANTHROPIC_CONFIG_DIR")[0].1,
            dir.join("anthropic").as_os_str()
        );
        // The first account is left as it is.
        let first = build_env(&presets::claude_code_subscription(), &|_| None, None).unwrap();
        assert!(
            !first
                .iter()
                .any(|(k, _)| k.to_string_lossy().contains("CONFIG_DIR"))
        );
    }

    #[test]
    fn an_account_without_its_folder_never_runs_on_the_first_one() {
        let good = work();
        let mut none = good.clone();
        none.account_dir = None;
        let mut other = good.clone();
        other.account_dir = Some(std::env::temp_dir().join("elsewhere"));
        let mut relative = good.clone();
        relative.account_dir = Some(good.id.clone().into());
        let mut keyed = good.clone();
        keyed.auth.mode = AuthMode::ApiKey;
        let mut renamed = good.clone();
        renamed.id = "..".into();
        let mut vendor = good.clone();
        vendor.account_of = Some("copilot-cli".into());
        let mut first = presets::claude_code_subscription();
        first.account_dir = good.account_dir.clone();
        for bad in [none, other, relative, keyed, renamed, vendor, first] {
            assert!(build_env(&bad, &|_| None, None).is_err(), "{bad:?}");
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_a_vendor_with_a_documented_way_has_further_accounts() {
        for p in PROFILES {
            let base = presets::all()
                .into_iter()
                .find(|s| s.id == p.agent_id)
                .unwrap();
            let made = further_account(&base, "Work");
            assert_eq!(made.is_ok(), p.agent_id == "claude-code", "{}", p.agent_id);
        }
        // An account of an account does not exist either.
        assert!(further_account(&work(), "More").is_err());
    }

    /// A second account is not a second allowance to work with at once.
    #[test]
    fn accounts_of_one_app_share_its_cap() {
        let base = presets::claude_code_subscription();
        assert_eq!(work().concurrency_key(), base.concurrency_key());
    }

    #[test]
    fn the_folder_and_the_link_stay_out_of_the_json() {
        let json = serde_json::to_string(&presets::claude_code_subscription()).unwrap();
        assert!(
            !json.contains("account_"),
            "existing digests must not change"
        );
        let s = work();
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("account_dir"));
        let back: ExternalAgentSpec = serde_json::from_str(
            &json.replace("\"account_of\"", "\"account_dir\":\"C:/x\",\"account_of\""),
        )
        .unwrap();
        assert_eq!(back.account_dir, None);
        assert_eq!(back.digest().unwrap(), s.digest().unwrap());
    }

    #[tokio::test]
    async fn only_the_accounts_own_folder_is_removed() {
        let root = tempfile::tempdir().unwrap();
        let mut s = work();
        s.account_dir = Some(root.path().join("accounts").join(&s.id));
        let beside = root.path().join("accounts").join("beside.txt");
        create_folder(&s).unwrap();
        create_folder(&s).unwrap();
        std::fs::write(&beside, "stays").unwrap();
        let dir = s.account_dir.clone().unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("f"), "x").unwrap();
        remove_folder(&s).await.unwrap();
        remove_folder(&s).await.unwrap();
        assert!(!dir.exists() && beside.exists());
        std::fs::write(&dir, "a file").unwrap();
        assert!(remove_folder(&s).await.is_err());
        assert!(
            remove_folder(&presets::claude_code_subscription())
                .await
                .is_err()
        );
        assert!(dir.exists());
    }
}
