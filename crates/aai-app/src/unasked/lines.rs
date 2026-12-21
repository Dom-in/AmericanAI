//! The things an employee can do, as a person would name them, and the calls
//! that stand for each. No rule is written here: a line only says which calls
//! to ask the gatekeeper about ([`aai_tools::ToolRegistry::preview`]).
//!
//! The calls of one line are chosen to be judged alike. A tool that is judged
//! differently depending on the call is in several lines (`shell.run`). A tool
//! this file does not know gets a line of its own from its schema, so a new
//! tool shows up instead of being left out.

use aai_tools::ToolDescriptor;
use serde::Serialize;
use serde_json::{Map, Value, json};

/// The folder in the example workspace that lines about deleting name. The
/// guard looks at what is on disk, so it has to exist.
pub(super) const EXAMPLE_FOLDER: &str = "old-folder";
/// The file in it.
pub(super) const EXAMPLE_FILE: &str = "old-folder/notes.txt";

/// The line for opening, listing and searching ordinary files.
pub(super) const READ_FILES: &str = "read_files";

/// The lines the owner's choice "open a pull request by itself" can cover.
pub(super) const OPENS_BY_ITSELF: [&str; 2] = ["git_push", "git_pull_request"];

/// What a person groups permissions by, in the order shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    FilesRead,
    FilesChange,
    Programs,
    Internet,
    Messages,
    Git,
    /// Tools of connected apps (MCP servers).
    Apps,
    /// Tasks, results, notes and plans.
    OwnWork,
    /// Special tools, and tools without a line of their own.
    Other,
}

pub(super) const GROUPS: [Group; 9] = [
    Group::FilesRead,
    Group::FilesChange,
    Group::Programs,
    Group::Internet,
    Group::Messages,
    Group::Git,
    Group::Apps,
    Group::OwnWork,
    Group::Other,
];

/// One thing an employee can do, with the calls it stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// The screen's text key.
    pub key: String,
    pub group: Group,
    /// A rule for everyone, shown apart: it is not something to give or take.
    pub for_everyone: bool,
    /// For a line without a text of its own: the tool's name, and the
    /// permission that names the connected app.
    pub tool: Option<(String, String)>,
    pub calls: Vec<(String, Value)>,
}

/// `(key, group, for everyone, calls)`; `Value::Null` stands for the smallest
/// arguments the tool's schema accepts.
type Known = (&'static str, Group, bool, Vec<(&'static str, Value)>);

fn known() -> Vec<Known> {
    use Group::*;
    let any = Value::Null;
    vec![
        (
            "read_files",
            FilesRead,
            false,
            vec![
                ("fs.read", json!({"path": "notes.txt"})),
                ("fs.list", any.clone()),
                ("fs.search", any.clone()),
            ],
        ),
        (
            "code_index",
            FilesRead,
            false,
            vec![
                ("code.map", any.clone()),
                ("code.symbols", any.clone()),
                ("code.outline", any.clone()),
                ("code.grep", any.clone()),
                ("code.read_range", any.clone()),
            ],
        ),
        (
            "inspect_programs",
            Other,
            false,
            vec![
                ("re.archive_list", any.clone()),
                ("re.diff", any.clone()),
                ("re.entropy", any.clone()),
                ("re.headers", any.clone()),
                ("re.hexdump", any.clone()),
                ("re.identify", any.clone()),
                ("re.strings", any.clone()),
                ("re.tools_detect", any.clone()),
            ],
        ),
        (
            "secret_files",
            FilesRead,
            true,
            vec![("fs.read", json!({"path": ".env"}))],
        ),
        (
            "outside_folder",
            FilesRead,
            true,
            vec![("fs.read", json!({"path": "../someone-else/notes.txt"}))],
        ),
        (
            "write_files",
            FilesChange,
            false,
            vec![
                ("fs.write", json!({"path": "notes.txt", "content": "Hello"})),
                (
                    "fs.edit",
                    json!({"path": "notes.txt", "old_string": "a", "new_string": "b"}),
                ),
                ("fs.move", json!({"from": "notes.txt", "to": "plan.txt"})),
            ],
        ),
        (
            "delete_file",
            FilesChange,
            false,
            vec![("fs.delete", json!({"path": EXAMPLE_FILE}))],
        ),
        (
            "delete_folder",
            FilesChange,
            false,
            vec![(
                "fs.delete",
                json!({"path": EXAMPLE_FOLDER, "recursive": true}),
            )],
        ),
        (
            "harmless_command",
            Programs,
            false,
            vec![("shell.run", json!({"program": "git", "args": ["status"]}))],
        ),
        (
            "look_at_pc",
            Programs,
            false,
            vec![("sys.detect_toolchains", any.clone())],
        ),
        (
            "project_program",
            Programs,
            false,
            vec![("shell.run", json!({"program": "npm", "args": ["test"]}))],
        ),
        (
            "wiping_command",
            Programs,
            true,
            vec![(
                "shell.run",
                json!({"program": "git", "args": ["reset", "--hard"]}),
            )],
        ),
        (
            "format_code",
            Programs,
            false,
            vec![("cargo.fmt", any.clone())],
        ),
        (
            "build_test",
            Programs,
            false,
            vec![
                ("cargo.build", any.clone()),
                ("cargo.test", any.clone()),
                ("cargo.clippy", any.clone()),
            ],
        ),
        (
            "install_programs",
            Programs,
            true,
            vec![(
                "shell.run",
                json!({"program": "npm", "args": ["install", "--global", "example"]}),
            )],
        ),
        (
            "web_search",
            Internet,
            false,
            vec![
                ("web.search", any.clone()),
                ("research.search", any.clone()),
            ],
        ),
        (
            "web_read",
            Internet,
            false,
            vec![
                ("web.fetch", any.clone()),
                ("research.start", any.clone()),
                ("research.fetch", any.clone()),
                ("research.cite", any.clone()),
                ("research.citations", any.clone()),
                ("research.finish", any.clone()),
            ],
        ),
        (
            "web_download",
            Internet,
            false,
            vec![("http.fetch", any.clone())],
        ),
        (
            "home_network",
            Internet,
            true,
            vec![("http.fetch", json!({"url": "http://192.168.1.1/"}))],
        ),
        (
            "message_colleague",
            Messages,
            false,
            vec![
                ("message.send", json!({"to": "employee", "body": "Hello"})),
                ("message.send", json!({"to": "channel", "body": "Hello"})),
            ],
        ),
        (
            "report_problem",
            Messages,
            false,
            vec![("message.escalate", any.clone())],
        ),
        (
            "message_owner",
            Messages,
            false,
            vec![("message.send", json!({"to": "owner", "body": "Hello"}))],
        ),
        (
            "message_everyone",
            Messages,
            false,
            vec![(
                "message.send",
                json!({"to": "announcements", "body": "Hello"}),
            )],
        ),
        (
            "read_messages",
            Messages,
            false,
            vec![
                ("message.read_inbox", any.clone()),
                ("message.read_channel", any.clone()),
                ("message.mark_handled", any.clone()),
            ],
        ),
        (
            "ask_owner",
            Messages,
            false,
            vec![(
                "owner.ask",
                json!({
                    "question": "Which colour?",
                    "choices": [{"label": "Blue"}, {"label": "Green"}],
                    "recommended": 1,
                    "reason": "It is easier to read.",
                }),
            )],
        ),
        (
            "git_look",
            Git,
            false,
            vec![
                ("git.status", any.clone()),
                ("git.diff", any.clone()),
                ("git.log", any.clone()),
            ],
        ),
        (
            "git_commit",
            Git,
            false,
            vec![("git.branch", any.clone()), ("git.commit", any.clone())],
        ),
        ("git_push", Git, false, vec![("git.push", any.clone())]),
        (
            "git_pull_request",
            Git,
            false,
            vec![("git.open_pull_request", any.clone())],
        ),
        (
            "own_task",
            OwnWork,
            false,
            vec![
                ("task.get", any.clone()),
                ("task.list", any.clone()),
                ("task.search", any.clone()),
                ("task.update_progress", any.clone()),
                ("task.add_link", any.clone()),
                ("task.comment", any.clone()),
            ],
        ),
        (
            "hand_in_result",
            OwnWork,
            false,
            vec![("task.record_result", any.clone())],
        ),
        (
            "hand_in_plan",
            OwnWork,
            false,
            vec![("plan.submit", any.clone())],
        ),
        (
            "suggest_task",
            OwnWork,
            false,
            vec![("task.propose", any.clone())],
        ),
        (
            "hire_options",
            OwnWork,
            false,
            vec![(crate::staffing::OPTIONS_TOOL, any.clone())],
        ),
        (
            "hire_models",
            OwnWork,
            false,
            vec![(
                crate::staffing::SET_UP_TOOL,
                json!({
                    "hire_id": "00000000-0000-7000-8000-000000000000",
                    "chain": {},
                    "reason": "Good at this job",
                }),
            )],
        ),
        (
            "own_notes",
            OwnWork,
            false,
            vec![
                ("memory.search", any.clone()),
                (
                    "memory.remember",
                    json!({"content": "A note", "kind": "fact", "scope": "employee"}),
                ),
            ],
        ),
        (
            "company_notes",
            OwnWork,
            false,
            vec![(
                "memory.remember",
                json!({"content": "A note", "kind": "fact", "scope": "company"}),
            )],
        ),
        (
            "knowledge_base",
            OwnWork,
            false,
            vec![
                ("knowledge.search", any.clone()),
                ("knowledge.read", any.clone()),
            ],
        ),
        (
            "research_notes",
            OwnWork,
            false,
            vec![
                ("research.add_question", any.clone()),
                ("research.add_source", any.clone()),
                ("research.add_quote", any.clone()),
                ("research.add_claim", any.clone()),
                ("research.list", any.clone()),
                ("research.check", any.clone()),
                ("research.export", any),
            ],
        ),
    ]
}

/// Tools no employee is offered or can call by itself: they carry the
/// questions of an outside agent program to the owner.
const NOT_FOR_MODELS: [&str; 1] = [crate::ext_agents::PERMISSION_TOOL];

/// Every line for these tools, in the order shown. Tools that are not
/// registered are left out; registered tools without a line get one.
pub fn lines(tools: &[&ToolDescriptor]) -> Vec<Line> {
    let find = |id: &str| tools.iter().find(|d| d.id == id);
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (key, group, for_everyone, calls) in known() {
        let calls: Vec<_> = calls
            .into_iter()
            .filter_map(|(id, args)| {
                let d = find(id)?;
                seen.insert(id);
                let args = if args.is_null() {
                    example(&d.input_schema)
                } else {
                    args
                };
                Some((id.to_string(), args))
            })
            .collect();
        if !calls.is_empty() {
            out.push(Line {
                key: key.into(),
                group,
                for_everyone,
                tool: None,
                calls,
            });
        }
    }
    let mut rest: Vec<_> = tools
        .iter()
        .filter(|d| !seen.contains(d.id.as_str()) && !NOT_FOR_MODELS.contains(&d.id.as_str()))
        .collect();
    rest.sort_by(|a, b| a.id.cmp(&b.id));
    for d in rest {
        out.push(Line {
            key: "tool".into(),
            group: if d.permission.starts_with("mcp.") {
                Group::Apps
            } else {
                Group::Other
            },
            for_everyone: false,
            tool: Some((d.name.clone(), d.permission.clone())),
            calls: vec![(d.id.clone(), example(&d.input_schema))],
        });
    }
    out
}

/// The smallest value `schema` accepts, as far as that can be told.
pub(super) fn example(schema: &Value) -> Value {
    if let Some(first) = schema.pointer("/enum/0") {
        return first.clone();
    }
    let min = |key: &str| schema.get(key).and_then(Value::as_u64).unwrap_or(0) as usize;
    let kind = match schema.get("type") {
        Some(Value::Array(kinds)) => kinds.first().and_then(Value::as_str),
        other => other.and_then(Value::as_str),
    };
    match kind {
        Some("string") => json!("x".repeat(min("minLength").clamp(1, 10_000))),
        Some("integer") | Some("number") => schema.get("minimum").cloned().unwrap_or(json!(1)),
        Some("boolean") => json!(false),
        Some("null") => Value::Null,
        Some("array") => {
            let item = schema.get("items").map(example).unwrap_or(Value::Null);
            Value::Array(vec![item; min("minItems").min(100)])
        }
        _ => {
            let mut o = Map::new();
            for name in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let field = schema.pointer(&format!("/properties/{name}"));
                let value = match (name, field) {
                    // Addresses are read before the rules are applied.
                    ("url", _) => json!("https://example.com/"),
                    (_, Some(field)) => example(field),
                    (_, None) => json!("x"),
                };
                o.insert(name.to_string(), value);
            }
            Value::Object(o)
        }
    }
}

/// The text keys of the lines, for a test that every one has its words.
#[cfg(test)]
pub(super) fn known_keys() -> impl Iterator<Item = &'static str> {
    known().into_iter().map(|(key, ..)| key)
}
