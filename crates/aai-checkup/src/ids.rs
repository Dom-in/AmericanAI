//! Stable finding ids. An id names one kind of problem forever: never reuse
//! or renumber one. `-000` in each group is "could not check".

pub const SEC_COULD_NOT_CHECK: &str = "AAI-SEC-000";
pub const APP_LOCK_OFF: &str = "AAI-SEC-001";
pub const AUDIT_RECORDS_LOST: &str = "AAI-SEC-002";
pub const AUDIT_TAMPER_DETECTED: &str = "AAI-SEC-003";
pub const EGRESS_ALLOW_ALL: &str = "AAI-SEC-004";
pub const DEFAULT_POLICY_PERMISSIVE: &str = "AAI-SEC-005";
pub const PACKAGES_INSTALL_UNASKED: &str = "AAI-SEC-006";

pub const BAK_COULD_NOT_CHECK: &str = "AAI-BAK-000";
pub const NO_BACKUP: &str = "AAI-BAK-001";
pub const BACKUP_OLD: &str = "AAI-BAK-002";
pub const BACKUP_LAST_FAILED: &str = "AAI-BAK-003";

pub const ORG_COULD_NOT_CHECK: &str = "AAI-ORG-000";
pub const COMPANY_FULL_ACCESS: &str = "AAI-ORG-001";
pub const COMPANY_UNAPPROVED_HIRING: &str = "AAI-ORG-002";
pub const EMPLOYEE_APPROVES_CRITICAL: &str = "AAI-ORG-003";

pub const MCP_COULD_NOT_CHECK: &str = "AAI-MCP-000";
pub const MCP_TOOL_UNGATED: &str = "AAI-MCP-001";
pub const MCP_LAUNCH_NOT_APPROVED: &str = "AAI-MCP-002";
pub const MCP_TOOL_CHANGED: &str = "AAI-MCP-003";
pub const MCP_SERVER_FAILING: &str = "AAI-MCP-004";

pub const SKL_COULD_NOT_CHECK: &str = "AAI-SKL-000";
pub const SKILL_QUARANTINED: &str = "AAI-SKL-001";
pub const SKILL_BAD_SIGNATURE: &str = "AAI-SKL-002";
pub const SKILL_SERIOUS_SCAN: &str = "AAI-SKL-003";
pub const SKILL_BROAD_FILESYSTEM: &str = "AAI-SKL-004";
pub const SKILL_AWAITING_REVIEW: &str = "AAI-SKL-005";

pub const BRG_COULD_NOT_CHECK: &str = "AAI-BRG-000";
pub const BRIDGE_BROAD_FILE_ROOT: &str = "AAI-BRG-001";
pub const BRIDGE_PEER_DORMANT: &str = "AAI-BRG-002";

pub const HLT_COULD_NOT_CHECK: &str = "AAI-HLT-000";
pub const RUNS_FAILING_ALIKE: &str = "AAI-HLT-001";
pub const MODEL_CALLS_FAILING: &str = "AAI-HLT-002";
pub const TOOL_CALLS_FAILING: &str = "AAI-HLT-003";
pub const RUN_STALLED: &str = "AAI-HLT-004";
pub const APPROVALS_WAITING: &str = "AAI-HLT-005";

pub const CST_COULD_NOT_CHECK: &str = "AAI-CST-000";
pub const TASK_COST_OUTLIER: &str = "AAI-CST-001";
pub const TASK_OVER_EMPLOYEE_CAP: &str = "AAI-CST-002";
pub const COMPANY_OVER_BUDGET: &str = "AAI-CST-003";

/// Every id, for documentation and for the uniqueness test.
pub const ALL: &[&str] = &[
    SEC_COULD_NOT_CHECK,
    APP_LOCK_OFF,
    AUDIT_RECORDS_LOST,
    AUDIT_TAMPER_DETECTED,
    EGRESS_ALLOW_ALL,
    DEFAULT_POLICY_PERMISSIVE,
    PACKAGES_INSTALL_UNASKED,
    BAK_COULD_NOT_CHECK,
    NO_BACKUP,
    BACKUP_OLD,
    BACKUP_LAST_FAILED,
    ORG_COULD_NOT_CHECK,
    COMPANY_FULL_ACCESS,
    COMPANY_UNAPPROVED_HIRING,
    EMPLOYEE_APPROVES_CRITICAL,
    MCP_COULD_NOT_CHECK,
    MCP_TOOL_UNGATED,
    MCP_LAUNCH_NOT_APPROVED,
    MCP_TOOL_CHANGED,
    MCP_SERVER_FAILING,
    SKL_COULD_NOT_CHECK,
    SKILL_QUARANTINED,
    SKILL_BAD_SIGNATURE,
    SKILL_SERIOUS_SCAN,
    SKILL_BROAD_FILESYSTEM,
    SKILL_AWAITING_REVIEW,
    BRG_COULD_NOT_CHECK,
    BRIDGE_BROAD_FILE_ROOT,
    BRIDGE_PEER_DORMANT,
    HLT_COULD_NOT_CHECK,
    RUNS_FAILING_ALIKE,
    MODEL_CALLS_FAILING,
    TOOL_CALLS_FAILING,
    RUN_STALLED,
    APPROVALS_WAITING,
    CST_COULD_NOT_CHECK,
    TASK_COST_OUTLIER,
    TASK_OVER_EMPLOYEE_CAP,
    COMPANY_OVER_BUDGET,
];

#[cfg(test)]
mod tests {
    use super::ALL;
    use std::collections::BTreeSet;

    #[test]
    fn ids_are_unique_and_well_formed() {
        let set: BTreeSet<_> = ALL.iter().collect();
        assert_eq!(set.len(), ALL.len());
        for id in ALL {
            let parts: Vec<_> = id.split('-').collect();
            assert_eq!(parts.len(), 3, "{id}");
            assert_eq!(parts[0], "AAI");
            assert_eq!(parts[1].len(), 3, "{id}");
            assert!(parts[2].len() == 3 && parts[2].chars().all(|c| c.is_ascii_digit()));
        }
    }
}
