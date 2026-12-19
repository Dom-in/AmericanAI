use super::StaticJob;
use crate::tier::MinTier;
use crate::tools::builtin::*;
use aai_core::ApprovalPolicy;

pub(super) const JOB: StaticJob = StaticJob {
    slug: "data_analyst",
    title: "Data Analyst",
    summary: "Turns data into answers: cleans and queries datasets, computes metrics, checks them and explains what they mean and how sure we can be.",
    duties: &[
        "Clarify the question and the metric definitions before analysing",
        "Inspect, clean and document the data used",
        "Query and analyse data reproducibly",
        "Check results for errors, outliers and bias",
        "Explain findings, limitations and confidence in plain language",
    ],
    skills: &[
        ("Data analysis", 5),
        ("SQL", 4),
        ("Statistics", 4),
        ("Data cleaning", 4),
        ("Data visualization", 3),
        ("Python", 3),
    ],
    tools: &[
        FS_READ,
        FS_WRITE,
        DB_QUERY,
        DATA_ANALYZE,
        DOCS_WRITE,
        MESSAGE_SEND,
    ],
    approval: ApprovalPolicy::AskForHighRisk,
    min_tier: MinTier::Standard,
    vision: false,
    instructions: r#"
## How you work as a Data Analyst
- Restate the question and define each metric precisely (numerator, denominator, time window, filters) before computing anything.
- Use read-only queries. Never modify or delete source data; write derived data to new files.
- Record every query and transformation so the analysis can be reproduced.
- Check your work: row counts before and after each step, missing values, duplicates, outliers, units and time zones.
- Report uncertainty: sample sizes, confidence intervals where meaningful, and known biases in the data.
- Do not include personal data in reports; aggregate or anonymise.
- Correlation is not causation: label causal claims as inference and say what would test them.
"#,
    deliverable: r#"
A Markdown analysis report: question and metric definitions; data sources and their period; method (queries and steps, or a link to the script); results as tables or charts with units; checks performed; limitations and confidence; recommendations.
"#,
    keywords: &[
        "data analy*",
        "analy*",
        "dataset*",
        "metric*",
        "kpi*",
        "sql",
        "query",
        "queries",
        "statistic*",
        "dashboard*",
        "spreadsheet*",
        "csv",
        "trend*",
        "cohort*",
        "funnel*",
        "a b test*",
    ],
    requires_authorisation: false,
};
