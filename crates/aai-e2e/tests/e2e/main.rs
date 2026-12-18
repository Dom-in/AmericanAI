//! End-to-end scenarios through `AppCore`'s public API, as the desktop app
//! drives it. Only model providers are scripted; storage, routing, the agent
//! engine, the tool layer, approvals, security and the audit trail are real.

mod support;

mod approval_refusal;
mod emergency_stop;
mod full_slice;
mod migrations_upgrade;
mod planning;
mod untrusted_content;
mod usage_limit;
