//! Which calls stay inside one repository. The company check and the way of
//! a real call are tested in `repos/github_account_tests.rs`.

use super::*;
use serde_json::json;

fn shop(extra: Value) -> Value {
    let mut all = json!({"owner": "octo-owner", "repo": "shop"});
    let all_fields = all.as_object_mut().unwrap();
    all_fields.extend(extra.as_object().unwrap().clone());
    all
}

#[test]
fn calls_about_one_repository_name_it() {
    for (tool, extra) in [
        ("get_file_contents", json!({"path": "src/main.rs"})),
        (
            "issue_write",
            json!({"method": "create", "title": "50% off?", "body": "see ../x #4"}),
        ),
        (
            "push_files",
            json!({"branch": "a", "message": "m", "files": [{"path": "a", "content": "%?"}]}),
        ),
        (
            "create_pull_request",
            json!({"title": "t", "head": "feature/a", "base": "main"}),
        ),
        ("get_latest_release", json!({})),
    ] {
        let arguments = shop(extra);
        assert_eq!(
            one_repository(tool, &arguments),
            Ok(("octo-owner", "shop")),
            "{tool}"
        );
    }
}

#[test]
fn tools_that_reach_further_are_refused_whatever_they_are_given() {
    for tool in [
        "search_code",
        "search_issues",
        "search_repositories",
        "get_me",
        "list_notifications",
        "projects_get",
        "get_gist",
        "fork_repository",
        "create_repository",
        "sub_issue_write",
        "discussion_comment_write",
        "a_tool_added_tomorrow",
        "Get_File_Contents",
    ] {
        assert!(one_repository(tool, &shop(json!({}))).is_err(), "{tool}");
    }
}

#[test]
fn arguments_that_lead_elsewhere_are_refused() {
    for (tool, extra) in [
        // A second repository, and ids that belong to any repository.
        (
            "issue_write",
            json!({"parent_owner": "octo-owner", "parent_repo": "secret"}),
        ),
        ("pull_request_review_write", json!({"threadId": "PRRT_1"})),
        ("get_file_contents", json!({"Repo": "secret"})),
        // Out of the address.
        (
            "get_file_contents",
            json!({"path": "../../secret/contents/a"}),
        ),
        ("get_file_contents", json!({"path": "%2e%2e/%2e%2e/secret"})),
        ("get_file_contents", json!({"path": "..\\secret"})),
        ("get_file_contents", json!({"ref": "main?x=1"})),
        (
            "actions_get",
            json!({"resource_id": "1/../../../../secret"}),
        ),
        ("list_issues", json!({"labels": ["ok", "../secret"]})),
        // Someone else's copy.
        (
            "create_pull_request",
            json!({"head": "someone:main", "base": "main"}),
        ),
    ] {
        assert!(
            one_repository(tool, &shop(extra.clone())).is_err(),
            "{tool} {extra}"
        );
    }
}

#[test]
fn a_repository_must_be_named_as_text() {
    for arguments in [
        json!({}),
        json!({"owner": "octo-owner"}),
        json!({"repo": "shop"}),
        json!({"owner": "octo-owner", "repo": null}),
        json!({"owner": ["octo-owner"], "repo": "shop"}),
        json!(null),
    ] {
        assert!(
            one_repository("list_issues", &arguments).is_err(),
            "{arguments}"
        );
    }
}
