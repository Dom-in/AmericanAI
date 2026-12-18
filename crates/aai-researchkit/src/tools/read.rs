//! `research.list`, `research.check`, `research.export`.

use super::{Kit, describe, opt_bool, opt_str, req_str, safe, safe_line};
use crate::export::export;
use crate::lint::{DEFAULT_MAX_AGE_MONTHS, LintOptions, LintReport, Severity, check};
use crate::model::*;
use aai_tools::{Effect, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use chrono::Utc;
use serde_json::{Value, json};
use std::sync::Arc;

/// Longest report draft accepted, in characters.
const MAX_DRAFT_CHARS: u64 = 200_000;

/// Append one formatted line to a `String`.
macro_rules! push_line {
    ($out:expr, $($arg:tt)*) => {{
        $out.push_str(&format!($($arg)*));
        $out.push('\n');
    }};
}

macro_rules! notebook_tool {
    ($name:ident) => {
        pub struct $name {
            descriptor: ToolDescriptor,
            kit: Arc<Kit>,
        }
    };
}

notebook_tool!(ResearchList);
notebook_tool!(ResearchCheck);
notebook_tool!(ResearchExport);

fn draft_schema(extra: Value) -> Value {
    let mut props = json!({
        "draft": {"type": "string", "minLength": 1, "maxLength": MAX_DRAFT_CHARS,
                  "description": "The Markdown report, citing claims as [C1] or [C1, C2]."},
    });
    if let (Some(p), Some(e)) = (props.as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    json!({"type": "object", "required": ["draft"], "additionalProperties": false, "properties": props})
}

/// The summary `research.list` shows: open questions, unsupported claims,
/// sources not yet quoted, plus dead and duplicate sources.
pub fn render_summary(nb: &Notebook) -> String {
    let mut out = format!(
        "Research notebook: {} questions, {} sources, {} quotes, {} claims.\n",
        nb.questions.len(),
        nb.sources.len(),
        nb.quotes.len(),
        nb.claims.len()
    );
    let open: Vec<_> = nb
        .questions
        .iter()
        .filter(|q| q.status == QuestionStatus::Open)
        .collect();
    section(
        &mut out,
        "Open questions",
        open.iter().map(|q| {
            format!(
                "{}: {}",
                Kind::Question.label(q.seq),
                safe_line(&q.text, 300)
            )
        }),
    );
    let unsupported = nb.claims.iter().filter_map(|c| {
        let sources = nb.claim_sources(c);
        let why = if sources.is_empty() {
            "links no quotes"
        } else if sources.iter().all(|s| !s.source_type.is_primary()) {
            "only secondary or forum sources"
        } else {
            return None;
        };
        Some(format!(
            "{} ({}, {why}): {}",
            Kind::Claim.label(c.seq),
            c.kind.as_str(),
            safe_line(&c.text, 300)
        ))
    });
    section(&mut out, "Unsupported claims", unsupported);
    let unquoted = nb
        .sources
        .iter()
        .filter(|s| !nb.quotes.iter().any(|q| q.source_seq == s.seq));
    section(
        &mut out,
        "Sources not yet quoted",
        unquoted.map(|s| {
            format!(
                "{} ({}): {} <{}>",
                Kind::Source.label(s.seq),
                s.source_type.as_str(),
                safe_line(&s.title, 200),
                safe_line(&s.normalized_url, 600)
            )
        }),
    );
    let flagged = nb.sources.iter().filter_map(|s| {
        let label = Kind::Source.label(s.seq);
        match (s.status, s.duplicate_of) {
            (SourceStatus::Dead, _) => Some(format!("{label} is marked dead")),
            (_, Some(of)) => Some(format!("{label} duplicates {}", Kind::Source.label(of))),
            _ => None,
        }
    });
    section(&mut out, "Dead or duplicate sources", flagged);
    out
}

fn section(out: &mut String, title: &str, items: impl Iterator<Item = String>) {
    let items: Vec<String> = items.collect();
    if items.is_empty() {
        push_line!(out, "{title}: none.");
    } else {
        push_line!(out, "{title}:");
        for i in items {
            push_line!(out, "- {i}");
        }
    }
}

/// Everything in the notebook, quotes inside `<quote>` blocks.
pub fn render_detail(nb: &Notebook) -> String {
    let mut out = String::from("\nAll records:\n");
    for q in &nb.questions {
        push_line!(
            out,
            "{} [{}] {}",
            Kind::Question.label(q.seq),
            q.status.as_str(),
            safe_line(&q.text, 1000)
        );
    }
    for s in &nb.sources {
        push_line!(
            out,
            "{} [{}{}] {} | {} | <{}> | published {} | accessed {}{}",
            Kind::Source.label(s.seq),
            s.source_type.as_str(),
            if s.status == SourceStatus::Dead {
                ", dead"
            } else {
                ""
            },
            safe_line(&s.title, 300),
            safe_line(s.publisher.as_deref().unwrap_or("unknown publisher"), 200),
            safe_line(&s.normalized_url, 1000),
            s.published_at
                .as_deref()
                .map_or("unknown".into(), |p| safe_line(p, 10)),
            s.accessed_at.format("%Y-%m-%d"),
            s.reliability_note
                .as_deref()
                .map_or(String::new(), |n| format!(" | note: {}", safe_line(n, 500))),
        );
    }
    for q in &nb.quotes {
        push_line!(
            out,
            "<quote id=\"{}\" source=\"{}\">",
            Kind::Quote.label(q.seq),
            Kind::Source.label(q.source_seq)
        );
        if let Some(l) = &q.location {
            push_line!(out, "location: {}", safe_line(l, 500));
        }
        push_line!(out, "{}\n</quote>", safe(&q.excerpt));
    }
    for c in &nb.claims {
        let quotes: Vec<String> = c.quote_seqs.iter().map(|q| Kind::Quote.label(*q)).collect();
        push_line!(
            out,
            "{} [{}] {} (quotes: {}{})",
            Kind::Claim.label(c.seq),
            c.kind.as_str(),
            safe_line(&c.text, 1000),
            if quotes.is_empty() {
                "none".into()
            } else {
                quotes.join(", ")
            },
            c.question_seq.map_or(String::new(), |q| format!(
                "; answers {}",
                Kind::Question.label(q)
            ))
        );
    }
    out
}

/// The lint result as text.
pub fn render_lint(report: &LintReport) -> String {
    let mut out = format!(
        "Citation check {}: {} errors, {} warnings over {} sentences ({} claim citations).\n",
        if report.passed() { "passed" } else { "FAILED" },
        report.errors(),
        report.warnings(),
        report.sentences_checked,
        report.claims_cited
    );
    for f in &report.findings {
        let sev = match f.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        let at = f
            .line
            .map_or("notebook".to_string(), |l| format!("line {l}"));
        push_line!(out, "- {at} [{sev} {}]: {}", f.code, safe(&f.message));
    }
    out
}

impl ResearchList {
    pub(crate) fn new(kit: Arc<Kit>) -> Self {
        let descriptor = describe(
            "research.list",
            "Research notebook status",
            "Show what is left to do in this task's research notebook: open questions, unsupported claims, sources \
             not yet quoted, and dead or duplicate sources. Pass `detail` to also see every question, source, quote \
             and claim.",
            json!({"type": "object", "additionalProperties": false,
                   "properties": {"detail": {"type": "boolean"}}}),
            "A summary of the notebook. Untrusted: titles and quotes come from web pages.",
            Effect::Read,
            4 * 1024,
        );
        Self { descriptor, kit }
    }
}

#[async_trait]
impl Tool for ResearchList {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let nb = self.kit.store.load(&Kit::scope(ctx)).await?;
        let mut text = render_summary(&nb);
        if opt_bool(&args, "detail") {
            text.push_str(&render_detail(&nb));
        }
        Ok(ToolOutput::text(text)
            .with_data(json!({
                "questions": nb.questions.len(),
                "open_questions": nb.questions.iter().filter(|q| q.status == QuestionStatus::Open).count(),
                "sources": nb.sources.len(),
                "quotes": nb.quotes.len(),
                "claims": nb.claims.len(),
            }))
            .untrusted())
    }
}

fn lint_options(args: &Value) -> LintOptions {
    let mut opts = LintOptions::new(Utc::now());
    opts.max_age_months = args
        .get("max_age_months")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_MAX_AGE_MONTHS, |m| m.clamp(1, 120) as u32);
    opts
}

impl ResearchCheck {
    pub(crate) fn new(kit: Arc<Kit>) -> Self {
        let descriptor = describe(
            "research.check",
            "Check report citations",
            "Lint a report draft against this task's notebook before delivering it. Every factual sentence needs a \
             claim marker such as [C3]; claims resting only on secondary sources, dead or duplicate sources, and \
             \"current\"/\"latest\" wording backed by dates older than `max_age_months` (default 12) are flagged. \
             Sentences that are questions, end in a colon, or start with Opinion:, Recommendation:, Note: or Scope: \
             need no citation.",
            draft_schema(
                json!({"max_age_months": {"type": "integer", "minimum": 1, "maximum": 120}}),
            ),
            "Pass or fail, with each finding's line, code and message.",
            Effect::Read,
            1024 * 1024,
        );
        Self { descriptor, kit }
    }
}

#[async_trait]
impl Tool for ResearchCheck {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let nb = self.kit.store.load(&Kit::scope(ctx)).await?;
        let report = check(&nb, req_str(&args, "draft")?, &lint_options(&args));
        Ok(ToolOutput::text(render_lint(&report))
            .with_data(serde_json::to_value(&report)?)
            .untrusted())
    }
}

impl ResearchExport {
    pub(crate) fn new(kit: Arc<Kit>) -> Self {
        let descriptor = describe(
            "research.export",
            "Export cited report",
            "Render the draft as the final Markdown report: claim markers become numbered citations [1], [2] and a \
             Sources list (title, publisher, URL, type, published and accessed dates) and any open questions are \
             appended. Refuses while research_check reports errors unless `force` is set.",
            draft_schema(json!({
                "title": {"type": "string", "maxLength": 300, "description": "Report title if the draft has none."},
                "force": {"type": "boolean", "description": "Export despite citation errors."},
                "max_age_months": {"type": "integer", "minimum": 1, "maximum": 120}
            })),
            "The Markdown report. Untrusted: source titles come from web pages.",
            Effect::Read,
            1024 * 1024,
        );
        Self { descriptor, kit }
    }
}

#[async_trait]
impl Tool for ResearchExport {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let nb = self.kit.store.load(&Kit::scope(ctx)).await?;
        let draft = req_str(&args, "draft")?;
        let report = check(&nb, draft, &lint_options(&args));
        if !report.passed() && !opt_bool(&args, "force") {
            return Err(ToolError::Execution(format!(
                "the draft has {} citation errors; fix them first:\n{}",
                report.errors(),
                render_lint(&report)
            )));
        }
        let title = opt_str(&args, "title")
            .map(|t| clean_text(t, MAX_LABEL_CHARS, "title"))
            .transpose()?;
        let done = export(&nb, draft, title.as_deref())?;
        let text = format!(
            "Report exported: {} sources cited; citation check {} errors, {} warnings.\n\n{}",
            done.cited.len(),
            report.errors(),
            report.warnings(),
            safe(&done.markdown)
        );
        Ok(ToolOutput::text(text)
            .with_data(json!({
                "markdown": done.markdown,
                "cited_sources": done.cited.iter().map(|s| Kind::Source.label(*s)).collect::<Vec<_>>(),
                "unsourced_claims": done.unsourced_claims.iter().map(|c| Kind::Claim.label(*c)).collect::<Vec<_>>(),
                "lint": report,
            }))
            .untrusted())
    }
}
