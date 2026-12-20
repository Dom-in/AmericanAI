//! The loop breaker: runaway protection for one run.
//!
//! Every settled tool call gets a fingerprint of its tool name, its
//! normalised arguments and its result. When the same fingerprint shows up
//! `warn_at` times among the run's last `window` calls, a short note is added
//! to the conversation telling the model it is repeating itself. If it
//! carries on to `park_at`, the run is parked as Blocked with a plain reason
//! for a person to look at. Nothing is ever cut off silently: each stage
//! publishes [`EventKind::AgentLoopDetected`], which the security audit
//! trail records.
//!
//! Tools that are expected to repeat (polling a build, waiting for CI) can
//! opt out through [`ToolExecutor::repeat_exempt`].

use super::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Thresholds of the loop breaker. A value of 0 turns that stage off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopGuardConfig {
    /// How many of the run's most recent tool calls are compared.
    pub window: u32,
    /// Identical calls within the window that earn the model a note.
    pub warn_at: u32,
    /// Identical calls within the window that park the run.
    pub park_at: u32,
}

impl Default for LoopGuardConfig {
    fn default() -> Self {
        Self {
            window: 20,
            warn_at: 3,
            park_at: 5,
        }
    }
}

impl LoopGuardConfig {
    /// Never warns and never parks.
    pub fn disabled() -> Self {
        Self {
            window: 0,
            warn_at: 0,
            park_at: 0,
        }
    }
}

/// What the loop breaker remembers about a run. Persisted with the run, so
/// a restart or a model switch does not reset the count.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LoopGuardState {
    /// Fingerprints of the most recent calls, oldest first.
    #[serde(default)]
    pub recent: Vec<u64>,
    /// Fingerprints the model has already been warned about.
    #[serde(default)]
    pub warned: Vec<u64>,
    /// A note waiting to be added once every call of the step has its result.
    #[serde(default)]
    pub note_due: Option<String>,
}

/// The loop breaker's verdict on one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Verdict {
    Fine,
    /// The `count`th identical call: tell the model.
    Warn {
        count: u32,
    },
    /// The `count`th identical call after enough warning: park the run.
    Park {
        count: u32,
    },
}

impl LoopGuardState {
    /// Record one call and say what to do about it.
    pub(super) fn observe(&mut self, cfg: &LoopGuardConfig, fingerprint: u64) -> Verdict {
        if cfg.window == 0 || (cfg.warn_at == 0 && cfg.park_at == 0) {
            return Verdict::Fine;
        }
        self.recent.push(fingerprint);
        let window = cfg.window as usize;
        if self.recent.len() > window {
            let excess = self.recent.len() - window;
            self.recent.drain(..excess);
        }
        let count = self.recent.iter().filter(|f| **f == fingerprint).count() as u32;
        if cfg.park_at > 0 && count >= cfg.park_at {
            return Verdict::Park { count };
        }
        if cfg.warn_at > 0 && count >= cfg.warn_at && !self.warned.contains(&fingerprint) {
            self.warned.push(fingerprint);
            return Verdict::Warn { count };
        }
        Verdict::Fine
    }

    /// Forget everything: the run was parked and a person will decide.
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Fingerprint of a call: tool, normalised arguments and result.
pub(super) fn fingerprint(tool: &str, args: &Value, out: &ToolOutput) -> u64 {
    let mut h = Fnv::default();
    h.write(tool.as_bytes());
    h.write(&[0]);
    h.write(normalise(args).to_string().as_bytes());
    h.write(&[0, u8::from(out.is_error)]);
    h.write(out.content.trim().as_bytes());
    h.0
}

/// Arguments in a canonical form: object keys sorted, null fields dropped,
/// strings trimmed. Two calls that differ only in those ways are the same
/// call.
pub(super) fn normalise(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for k in keys {
                let item = &map[k];
                if !item.is_null() {
                    out.insert(k.clone(), normalise(item));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(normalise).collect()),
        Value::String(s) => Value::String(s.trim().to_string()),
        other => other.clone(),
    }
}

/// FNV-1a, 64 bit. Stable across builds and Rust versions, unlike the
/// standard hasher, so fingerprints persisted with a run stay comparable.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

impl Engine {
    /// Run the loop breaker over a call that just got its result. Returns
    /// whether the run was parked.
    pub(super) async fn check_repeat(
        &self,
        run: &mut Run,
        name: &str,
        args: &Value,
        out: &ToolOutput,
    ) -> Result<bool, RuntimeError> {
        if out.cancelled || self.tools.repeat_exempt(name) {
            return Ok(false);
        }
        let cfg = self.cfg.loop_guard;
        match run
            .state
            .loop_guard
            .observe(&cfg, fingerprint(name, args, out))
        {
            Verdict::Fine => Ok(false),
            Verdict::Warn { count } => {
                run.state.loop_guard.note_due = Some(format!(
                    "Note from AmericanAI: you have now called `{name}` {count} times with the same \
                     arguments and got the same result each time. Repeating it will not change the \
                     outcome. Use what you already have, try a different approach, or report a \
                     blocker. If you repeat it again, your work will be stopped for a person to review."
                ));
                self.store.save(run).await?;
                self.publish(
                    EventKind::AgentLoopDetected,
                    format!(
                        "{} repeated `{name}` {count} times with the same result; it was told to change approach",
                        run.state.identity.name
                    ),
                    run,
                    json!({"stage": "warned", "tool": name, "count": count}),
                );
                Ok(false)
            }
            Verdict::Park { count } => {
                let reason = format!(
                    "stopped by the loop breaker: `{name}` was called {count} times with the same \
                     arguments and the same result, after a warning. Check the run, then resume or \
                     reassign it."
                );
                run.state.loop_guard.reset();
                if !run.state.notes.blockers.contains(&reason) {
                    run.state.notes.blockers.push(reason.clone());
                }
                self.stop(
                    run,
                    AgentStatus::Blocked,
                    reason.clone(),
                    StopCause::LoopBreaker,
                )
                .await?;
                self.publish(
                    EventKind::AgentLoopDetected,
                    format!(
                        "{} was parked for repeating `{name}` {count} times",
                        run.state.identity.name
                    ),
                    run,
                    json!({"stage": "parked", "tool": name, "count": count, "reason": reason}),
                );
                self.publish(
                    EventKind::AgentBlocked,
                    format!("{} is blocked: {reason}", run.state.identity.name),
                    run,
                    json!({"reason": reason, "needs": "a person to review a repeating run"}),
                );
                Ok(true)
            }
        }
    }

    /// Add the loop breaker's note to the conversation, once every call of
    /// the step has its result (so no provider sees text between a call and
    /// its result).
    pub(super) async fn flush_loop_note(&self, run: &mut Run) -> Result<(), RuntimeError> {
        if let Some(note) = run.state.loop_guard.note_due.take() {
            self.store
                .append_message(run.id, &Message::user(note))
                .await?;
            self.store.save(run).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(window: u32, warn_at: u32, park_at: u32) -> LoopGuardConfig {
        LoopGuardConfig {
            window,
            warn_at,
            park_at,
        }
    }

    #[test]
    fn warns_once_then_parks() {
        let c = cfg(10, 2, 4);
        let mut s = LoopGuardState::default();
        assert_eq!(s.observe(&c, 7), Verdict::Fine);
        assert_eq!(s.observe(&c, 7), Verdict::Warn { count: 2 });
        assert_eq!(s.observe(&c, 7), Verdict::Fine, "warned only once");
        assert_eq!(s.observe(&c, 7), Verdict::Park { count: 4 });
    }

    #[test]
    fn only_the_window_counts() {
        let c = cfg(3, 2, 3);
        let mut s = LoopGuardState::default();
        for f in [1, 2, 3, 1, 4, 5, 1] {
            assert_eq!(s.observe(&c, f), Verdict::Fine, "{f}");
        }
        assert_eq!(s.recent, vec![4, 5, 1]);
    }

    #[test]
    fn zero_turns_a_stage_off() {
        let mut s = LoopGuardState::default();
        for _ in 0..50 {
            assert_eq!(s.observe(&LoopGuardConfig::disabled(), 1), Verdict::Fine);
        }
        let warn_only = cfg(10, 2, 0);
        let mut s = LoopGuardState::default();
        let verdicts: Vec<_> = (0..10).map(|_| s.observe(&warn_only, 1)).collect();
        assert!(verdicts.iter().all(|v| !matches!(v, Verdict::Park { .. })));
        let park_only = cfg(10, 0, 3);
        let mut s = LoopGuardState::default();
        assert_eq!(s.observe(&park_only, 1), Verdict::Fine);
        assert_eq!(s.observe(&park_only, 1), Verdict::Fine);
        assert_eq!(s.observe(&park_only, 1), Verdict::Park { count: 3 });
    }

    #[test]
    fn fingerprints_ignore_key_order_nulls_and_padding() {
        let out = ToolOutput::ok("same");
        let a = fingerprint("fs.read", &json!({"path": "a.rs", "range": [1, 2]}), &out);
        let b = fingerprint(
            "fs.read",
            &json!({"range": [1, 2], "path": "  a.rs ", "extra": null}),
            &out,
        );
        assert_eq!(a, b);
    }

    #[test]
    fn fingerprints_differ_by_tool_arguments_and_result() {
        let args = json!({"path": "a.rs"});
        let base = fingerprint("fs.read", &args, &ToolOutput::ok("x"));
        assert_ne!(base, fingerprint("fs.list", &args, &ToolOutput::ok("x")));
        assert_ne!(
            base,
            fingerprint("fs.read", &json!({"path": "b.rs"}), &ToolOutput::ok("x"))
        );
        assert_ne!(base, fingerprint("fs.read", &args, &ToolOutput::ok("y")));
        assert_ne!(base, fingerprint("fs.read", &args, &ToolOutput::error("x")));
    }

    #[test]
    fn fingerprints_are_stable_across_builds() {
        // Persisted with the run: a change here would make old runs forget
        // their history. Update deliberately, never by accident.
        assert_eq!(
            fingerprint("t", &json!({"a": 1}), &ToolOutput::ok("r")),
            fingerprint("t", &json!({"a": 1}), &ToolOutput::ok("r"))
        );
        let mut h = Fnv::default();
        h.write(b"a");
        assert_eq!(h.0, 0xaf63_dc4c_8601_ec8c);
    }
}
