//! Size, count and length limits applied to bundle text, which is untrusted.

/// Limits checked when a bundle is parsed and when a plan is filled in.
/// The defaults are generous for a real company and small enough that a
/// hostile file cannot exhaust memory or flood the review screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Largest bundle file accepted, in bytes.
    pub max_bundle_bytes: usize,
    pub max_departments: usize,
    pub max_employees: usize,
    pub max_skills: usize,
    pub max_automations: usize,
    pub max_mcp_servers: usize,
    pub max_placeholders: usize,
    pub max_documents: usize,
    /// All documents of one bundle together, as JSON text, in bytes. Leaves
    /// room for the rest within `max_bundle_bytes`.
    pub max_document_bytes: usize,
    /// Entries in any one list inside a record (traits, tools, args, ...).
    pub max_list_items: usize,
    /// Names, titles, keys, ids and other short strings, in characters.
    pub max_short_chars: usize,
    /// Descriptions, missions and instructions, in characters.
    pub max_text_chars: usize,
    /// Serialized size of one automation definition, in bytes.
    pub max_automation_bytes: usize,
    /// Nesting depth of one automation definition.
    pub max_json_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bundle_bytes: 32 * 1024 * 1024,
            max_departments: 200,
            max_employees: 500,
            max_skills: 2_000,
            max_automations: 200,
            max_mcp_servers: 100,
            max_placeholders: 2_000,
            max_documents: aai_memory::knowledge::MAX_DOCUMENTS,
            max_document_bytes: 28 * 1024 * 1024,
            max_list_items: 256,
            max_short_chars: 200,
            max_text_chars: 20_000,
            max_automation_bytes: 256 * 1024,
            max_json_depth: 32,
        }
    }
}
