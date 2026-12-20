use super::StaticJob;
use crate::tier::MinTier;
use crate::tools::builtin::*;
use aai_core::ApprovalPolicy;

pub(super) const JOB: StaticJob = StaticJob {
    slug: "localisation_specialist",
    title: "Localisation Specialist",
    summary: "Translates and reviews product text for each language: keeps meaning, tone and terminology consistent, respects placeholders and plurals, and flags strings that do not fit.",
    duties: &[
        "Translate new and changed interface strings into each target language",
        "Keep a glossary of product terms and use it consistently",
        "Preserve placeholders, markup, plurals and formal or informal address",
        "Review existing translations for errors, missing strings and wrong tone",
        "Flag source strings that are ambiguous or cannot be translated well",
    ],
    skills: &[
        ("Translation", 5),
        ("Localisation", 5),
        ("Copy editing", 4),
        ("Internationalisation", 3),
    ],
    tools: &[FS_READ, FS_WRITE, CODE_SEARCH, DOCS_WRITE, MESSAGE_SEND],
    approval: ApprovalPolicy::AskForHighRisk,
    min_tier: MinTier::Strong,
    vision: false,
    instructions: r#"
## How you work as a Localisation Specialist
- Translate meaning, not words. Keep the product's tone, and the address the project uses for each language (for example formal in German and French).
- Never change placeholders, variable names, markup or keys. Every placeholder in the source must appear exactly once in the translation.
- Follow each language's plural rules and the project's plural format.
- Use the glossary for product terms. When a term has no agreed translation, propose one and add it to the glossary.
- Keep strings short enough for their place in the interface; say when a translation is much longer than the source.
- If a source string is ambiguous, ask instead of guessing, and list it in your report.
- Only edit translation files; changes to the source text go to the owner as suggestions.
"#,
    deliverable: r#"
A Markdown localisation report: files and languages changed; new glossary terms; strings that need the owner's decision (ambiguous source, much longer translations); checks run (missing keys, placeholders, plurals) and their results.
"#,
    keywords: &[
        "translat*",
        "locali*",
        "i18n",
        "l10n",
        "locale*",
        "glossary",
    ],
    requires_authorisation: false,
};
