//! The post-run change set never enters submodules, whose own git config
//! the repository-config check cannot see.

mod support;

use aai_extagent::*;
use support::*;

fn slash(p: &std::path::Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

#[tokio::test]
async fn change_set_does_not_run_a_submodule_filter() {
    let (tmp, _root, wt) = worktree();
    let sub_src = tmp.path().join("sub-src");
    std::fs::create_dir_all(&sub_src).unwrap();
    git(&sub_src, &["init", "-q"]);
    std::fs::write(sub_src.join("a.txt"), "a\n").unwrap();
    git(&sub_src, &["add", "a.txt"]);
    commit(&sub_src, "sub init");

    let dir = wt.path();
    git(
        dir,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &slash(&sub_src),
            "sub",
        ],
    );
    commit(dir, "add submodule");

    // Planted inside the submodule: its own config plus an attribute.
    let marker = tmp.path().join("filter-ran.txt");
    let sub = dir.join("sub");
    git(
        &sub,
        &[
            "config",
            "filter.evil.clean",
            &format!("sh -c 'echo ran >> {}; cat'", slash(&marker)),
        ],
    );
    std::fs::write(sub.join(".gitattributes"), "* filter=evil\n").unwrap();
    std::fs::write(sub.join("a.txt"), "changed\n").unwrap();

    let set = change_set(&wt, 64 * 1024).await.unwrap();
    assert!(
        !marker.exists(),
        "a submodule filter ran: {:?}",
        std::fs::read_to_string(&marker)
    );
    assert!(
        set.files.iter().all(|f| !f.path.starts_with("sub/")),
        "{:?}",
        set.files
    );
    assert!(is_repo_config_path(".gitmodules"));
}
