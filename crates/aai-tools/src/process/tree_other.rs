use crate::error::ToolError;

/// No job objects here: `kill_on_drop` plus the explicit kill in
/// `run_process` stop the direct child only.
pub struct TreeGuard;

impl TreeGuard {
    pub fn attach(_child: &tokio::process::Child) -> Result<Self, ToolError> {
        Ok(Self)
    }

    pub fn terminate(&self) {}
}
