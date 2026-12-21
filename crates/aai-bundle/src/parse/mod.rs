//! Reading bundle text. The text is untrusted: size, version, shape, counts,
//! string lengths and every internal reference are checked before anything
//! else looks at it.

use crate::error::{BundleError, BundleResult};
use crate::integrity::verify;
use crate::limits::Limits;
use crate::model::{
    BUNDLE_FORMAT, BUNDLE_SCHEMA_VERSION, Bundle, COMPANY_KEY, OriginDef, Payload, ReadersDef,
    ScopeDef,
};
use serde_json::Value;
use std::collections::HashSet;

mod sections;

/// How many problems a rejection lists at most.
const MAX_REPORTED: usize = 20;

/// Parse and validate bundle text. Unknown formats and schema versions are
/// rejected, as is any field this version does not know. When the bundle
/// carries an integrity digest it must match.
pub fn parse_bundle(text: &str, limits: &Limits) -> BundleResult<Bundle> {
    if text.len() > limits.max_bundle_bytes {
        return Err(BundleError::rejected(format!(
            "the file is {} bytes; the limit is {} bytes",
            text.len(),
            limits.max_bundle_bytes
        )));
    }
    let value: Value = serde_json::from_str(text)
        .map_err(|e| BundleError::rejected(format!("not valid JSON: {e}")))?;
    let Value::Object(top) = &value else {
        return Err(BundleError::rejected("the top level must be a JSON object"));
    };
    match top.get("format").and_then(Value::as_str) {
        Some(BUNDLE_FORMAT) => {}
        other => {
            return Err(BundleError::rejected(format!(
                "not an AmericanAI company bundle (format {other:?}, expected {BUNDLE_FORMAT:?})"
            )));
        }
    }
    match top.get("schema_version").and_then(Value::as_u64) {
        Some(v) if v == u64::from(BUNDLE_SCHEMA_VERSION) => {}
        Some(v) => {
            return Err(BundleError::rejected(format!(
                "schema version {v} is not supported; this version of AmericanAI reads version \
                 {BUNDLE_SCHEMA_VERSION}"
            )));
        }
        None => return Err(BundleError::rejected("schema_version is missing")),
    }
    let bundle: Bundle = serde_json::from_value(value)
        .map_err(|e| BundleError::rejected(format!("unexpected content: {e}")))?;
    validate_payload(&bundle.payload, limits)?;
    if let Some(integrity) = &bundle.integrity {
        verify(integrity, &bundle.payload)?;
    }
    Ok(bundle)
}

/// Every structural check on a payload; all problems are reported together.
pub fn validate_payload(p: &Payload, limits: &Limits) -> BundleResult<()> {
    let mut c = Checker {
        limits,
        problems: Vec::new(),
    };
    c.check(p);
    if c.problems.is_empty() {
        return Ok(());
    }
    let total = c.problems.len();
    c.problems.truncate(MAX_REPORTED);
    let more = if total > MAX_REPORTED {
        format!(" (and {} more)", total - MAX_REPORTED)
    } else {
        String::new()
    };
    Err(BundleError::Rejected(format!(
        "{}{more}",
        c.problems.join("; ")
    )))
}

pub(super) struct Checker<'a> {
    pub(super) limits: &'a Limits,
    pub(super) problems: Vec<String>,
}

impl Checker<'_> {
    pub(super) fn problem(&mut self, msg: String) {
        self.problems.push(msg);
    }

    fn count(&mut self, what: &str, n: usize, max: usize) {
        if n > max {
            self.problem(format!("{n} {what}; at most {max} are accepted"));
        }
    }

    pub(super) fn short(&mut self, what: &str, s: &str) {
        if s.chars().count() > self.limits.max_short_chars {
            self.problem(format!(
                "{what} is longer than {} characters",
                self.limits.max_short_chars
            ));
        }
        if s.chars().any(char::is_control) {
            self.problem(format!("{what} contains control characters"));
        }
    }

    pub(super) fn text(&mut self, what: &str, s: &str) {
        if s.chars().count() > self.limits.max_text_chars {
            self.problem(format!(
                "{what} is longer than {} characters",
                self.limits.max_text_chars
            ));
        }
        if s.chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t' && c != '\r')
        {
            self.problem(format!("{what} contains control characters"));
        }
    }

    fn list(&mut self, what: &str, items: &[String], long: bool) {
        if items.len() > self.limits.max_list_items {
            self.problem(format!(
                "{what} has {} entries; at most {}",
                items.len(),
                self.limits.max_list_items
            ));
            return;
        }
        for s in items {
            if long {
                self.text(what, s)
            } else {
                self.short(what, s)
            }
        }
    }

    fn key(&mut self, what: &str, k: &str) {
        let ok = !k.is_empty()
            && k.len() <= 64
            && k.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
        if !ok {
            self.problem(format!("{what} has an invalid key {:?}", truncate(k)));
        }
    }

    pub(super) fn known(&mut self, what: &str, k: &str, set: &HashSet<&str>) {
        if !set.contains(k) {
            self.problem(format!("{what} refers to unknown {:?}", truncate(k)));
        }
    }

    fn money(&mut self, what: &str, v: Option<f64>) {
        if let Some(x) = v
            && (!x.is_finite() || x < 0.0)
        {
            self.problem(format!("{what} must be a non-negative amount"));
        }
    }

    fn check(&mut self, p: &Payload) {
        let l = self.limits;
        self.count("departments", p.departments.len(), l.max_departments);
        self.count("employees", p.employees.len(), l.max_employees);
        self.count("skills", p.skills.len(), l.max_skills);
        self.count("automations", p.automations.len(), l.max_automations);
        self.count("MCP servers", p.mcp_servers.len(), l.max_mcp_servers);
        self.count("placeholders", p.placeholders.len(), l.max_placeholders);
        self.count("documents", p.documents.len(), l.max_documents);
        if !self.problems.is_empty() {
            return;
        }

        let co = &p.company;
        self.short("company name", &co.name);
        if co.name.trim().is_empty() {
            self.problem("company name is empty".into());
        }
        self.text("company description", &co.description);
        self.text("company mission", &co.mission);
        self.money("company monthly budget", co.monthly_budget_usd);
        self.list("company allowed tools", &co.policy.allowed_tools, false);

        let mut all_keys: HashSet<&str> = HashSet::from([COMPANY_KEY]);
        let keyed = (p.departments.iter().map(|d| ("department", d.key.as_str())))
            .chain(p.employees.iter().map(|e| ("employee", e.key.as_str())))
            .chain(p.automations.iter().map(|a| ("automation", a.key.as_str())))
            .chain(p.mcp_servers.iter().map(|m| ("MCP server", m.key.as_str())))
            .chain(p.documents.iter().map(|d| ("document", d.key.as_str())));
        for (what, k) in keyed {
            self.key(what, k);
            if !all_keys.insert(k) {
                self.problem(format!("key {:?} is used more than once", truncate(k)));
            }
        }
        let depts: HashSet<&str> = p.departments.iter().map(|d| d.key.as_str()).collect();
        let emps: HashSet<&str> = p.employees.iter().map(|e| e.key.as_str()).collect();
        let mut fills: HashSet<&str> = HashSet::new();
        for ph in &p.placeholders {
            self.key("placeholder", &ph.key);
            self.text(&format!("placeholder {}", ph.key), &ph.description);
            if !fills.insert(ph.key.as_str()) {
                self.problem(format!(
                    "placeholder {:?} is listed twice",
                    truncate(&ph.key)
                ));
            }
        }

        for d in &p.departments {
            let w = format!("department {}", d.key);
            self.short(&w, &d.name);
            self.text(&w, &d.description);
            if let Some(parent) = &d.parent {
                self.known(&w, parent, &depts);
            }
            if let Some(head) = &d.head {
                self.known(&w, head, &emps);
            }
        }
        for e in &p.employees {
            let w = format!("employee {}", e.key);
            for s in [&e.name, &e.title, &e.communication_style] {
                self.short(&w, s);
            }
            if e.name.trim().is_empty() {
                self.problem(format!("{w} has no name"));
            }
            self.text(&w, &e.description);
            self.list(&w, &e.traits, false);
            self.list(&w, &e.responsibilities, true);
            self.list(&w, &e.tool_permissions, false);
            self.list(&w, &e.model_hints.preferred_models, false);
            self.money(&w, e.model_hints.max_cost_per_task_usd);
            if e.proficiencies.len() > l.max_list_items {
                self.problem(format!("{w} has too many proficiencies"));
            }
            for s in &e.proficiencies {
                self.short(&w, &s.name);
            }
            if let Some(d) = &e.department {
                self.known(&w, d, &depts);
            }
            if let Some(m) = &e.manager {
                self.known(&w, m, &emps);
            }
            for d in &e.dotted_line_departments {
                self.known(&w, d, &depts);
            }
            if let Some(OriginDef::Package {
                package_id,
                version,
                content_path,
                content_hash,
            }) = &e.origin
            {
                if let Err(why) = aai_skills::manifest::validate_package_id(package_id) {
                    self.problem(format!("{w}: package id {why}"));
                }
                for s in [version, content_path, content_hash] {
                    self.short(&w, s);
                }
            }
        }
        for s in &p.skills {
            self.short("skill package id", &s.package_id);
            self.short("skill name", &s.skill);
            match &s.scope {
                ScopeDef::Company => {}
                ScopeDef::Department(k) => self.known("skill assignment", k, &depts),
                ScopeDef::Employee(k) => self.known("skill assignment", k, &emps),
            }
        }
        let refs: HashSet<&str> = depts.union(&emps).copied().chain([COMPANY_KEY]).collect();
        for a in &p.automations {
            self.automation(a, &fills, &refs);
        }
        for m in &p.mcp_servers {
            self.mcp(m, &fills, &emps);
        }
        // Length and content of the text are judged one by one in the
        // preview, so that one document cannot stop the whole import.
        for d in &p.documents {
            let w = format!("document {}", d.key);
            match &d.readers {
                ReadersDef::Company => {}
                ReadersDef::Department(k) => self.known(&w, k, &depts),
                ReadersDef::Employees(keys) => {
                    self.count(&format!("readers of {w}"), keys.len(), l.max_employees);
                    for k in keys {
                        self.known(&w, k, &emps);
                    }
                }
            }
        }
        self.acyclic(
            "department",
            p.departments
                .iter()
                .map(|d| (d.key.as_str(), d.parent.as_deref())),
        );
        self.acyclic(
            "reporting line",
            p.employees
                .iter()
                .map(|e| (e.key.as_str(), e.manager.as_deref())),
        );
    }
}

pub(super) fn truncate(s: &str) -> String {
    s.chars().take(40).collect()
}
