//! Who can take part in a conversation.

use crate::error::CommsError;
use aai_core::id::EmployeeId;
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// An author or recipient of messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum Participant {
    /// The human user who owns the companies.
    Owner,
    /// Another signed-in person (an admin or a manager), by user id. Reads
    /// and writes only where they are a member.
    Person(Uuid),
    /// A persistent AI employee.
    Employee(EmployeeId),
    /// The platform itself (automatic notices, handover records).
    System,
}

impl Participant {
    /// Stable storage key: `owner`, `system`, `person:<uuid>` or `employee:<uuid>`.
    pub fn key(&self) -> String {
        match self {
            Self::Owner => "owner".to_string(),
            Self::System => "system".to_string(),
            Self::Person(id) => format!("person:{id}"),
            Self::Employee(id) => format!("employee:{id}"),
        }
    }

    pub fn from_key(key: &str) -> Result<Self, CommsError> {
        match key {
            "owner" => Ok(Self::Owner),
            "system" => Ok(Self::System),
            other => other
                .split_once(':')
                .and_then(|(kind, id)| match kind {
                    "employee" => id.parse().ok().map(Self::Employee),
                    "person" => id.parse().ok().map(Self::Person),
                    _ => None,
                })
                .ok_or_else(|| CommsError::corrupt(format!("participant key {key:?}"))),
        }
    }

    /// The owner or another signed-in person.
    pub fn is_human(&self) -> bool {
        matches!(self, Self::Owner | Self::Person(_))
    }

    pub fn employee_id(&self) -> Option<EmployeeId> {
        match self {
            Self::Employee(id) => Some(*id),
            _ => None,
        }
    }
}

impl fmt::Display for Participant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.key())
    }
}

impl From<EmployeeId> for Participant {
    fn from(id: EmployeeId) -> Self {
        Self::Employee(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        for p in [
            Participant::Owner,
            Participant::System,
            Participant::Person(Uuid::now_v7()),
            Participant::Employee(EmployeeId::new()),
        ] {
            assert_eq!(Participant::from_key(&p.key()).unwrap(), p);
        }
    }

    #[test]
    fn malformed_keys_are_reported_not_defaulted() {
        assert!(Participant::from_key("employee:not-a-uuid").is_err());
        assert!(Participant::from_key("person:").is_err());
        assert!(Participant::from_key("").is_err());
        assert!(Participant::from_key("admin").is_err());
    }

    #[test]
    fn json_shape_is_tagged() {
        let id = EmployeeId::new();
        assert_eq!(
            serde_json::to_value(Participant::Owner).unwrap(),
            serde_json::json!({"type": "owner"})
        );
        assert_eq!(
            serde_json::to_value(Participant::Employee(id)).unwrap(),
            serde_json::json!({"type": "employee", "id": id})
        );
    }
}
