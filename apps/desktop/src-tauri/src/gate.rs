//! The command gate: while the app is locked, only signing in, the
//! emergency stop and the appearance settings reach their handlers.
//! Everything else is refused before it runs, whatever the webview sends.

/// Commands that work on the lock screen.
pub const ALLOWED_WHILE_LOCKED: &[&str] = &[
    "session_state",
    "session_unlock",
    "session_recover",
    // Stopping is never blocked; releasing still needs a signed-in person.
    "emergency_stop_get",
    "emergency_stop_set",
    // The lock screen is the app showing: the start worked. Leaving a safe
    // start only restarts the app, which anyone at the desk can do anyway.
    "startup_ready",
    "safe_mode_active",
    "safe_mode_leave",
    // The lock screen follows the chosen theme.
    "settings_get",
    // Closing the app stays possible; the status then holds counts, no names,
    // and remembering a choice still needs a signed-in person.
    "lifecycle_status",
    "lifecycle_close",
    "lifecycle_texts_set",
];

pub fn allowed_while_locked(command: &str) -> bool {
    ALLOWED_WHILE_LOCKED.contains(&command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_screen_commands_exist_and_nothing_else_passes() {
        let listed: Vec<&str> = include_str!("../commands.list")
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        for cmd in ALLOWED_WHILE_LOCKED {
            assert!(listed.contains(cmd), "{cmd} is not a command");
        }
        for cmd in [
            "tasks_list",
            "chat_send",
            "approval_approve",
            "backup_create",
            "restore_stage",
            "session_lock",
            "lock_disable",
            "report_build",
            "lifecycle_prefs_set",
        ] {
            assert!(
                !allowed_while_locked(cmd),
                "{cmd} must be refused while locked"
            );
        }
    }
}
