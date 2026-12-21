//! Paired Bridge devices: what they may do on this computer.
//!
//! Where the Bridge listens is not checked: the application only ever listens
//! on one private address the owner chose (`aai_bridge::net`), and shows it on
//! the Bridge Network page.

use super::{Ctx, age};
use crate::error::{CheckResult, parse_json, parse_time};
use crate::finding::{Finding, Fix, FixAction, Severity, Subject};
use crate::paths::broad_root;
use crate::{ids, sql};
use aai_bridge::grants::GrantSet;

fn revoke(device_id: &str) -> Fix {
    Fix::new(
        "Unpair this device",
        FixAction::RevokeBridgePeer {
            device_id: device_id.to_string(),
        },
    )
}

/// The grants beyond the default (resource reports), in plain words.
fn powers(g: &GrantSet) -> Vec<&'static str> {
    let mut p = Vec::new();
    if g.run_tasks {
        p.push("run tasks");
    }
    if g.serve_inference {
        p.push("serve models");
    }
    if g.request_inference {
        p.push("use this computer's models");
    }
    if g.view_logs {
        p.push("read logs");
    }
    if g.file_transfer.is_some() {
        p.push("write files");
    }
    p
}

pub(crate) async fn run(cx: &Ctx<'_>) -> CheckResult<Vec<Finding>> {
    let mut out = Vec::new();
    let peers: Vec<(String, String, String, String, Option<String>)> =
        sqlx::query_as(sql::BRIDGE_ACTIVE_PEERS)
            .fetch_all(cx.pool)
            .await?;
    for (id, name, grants, paired_at, last_seen) in peers {
        let grants: GrantSet = parse_json("grants of Bridge device", &id, &grants)?;
        let subject = || Subject::new("bridge_peer", id.clone(), Some(name.clone()));

        if let Some(files) = &grants.file_transfer {
            let root = files.root.to_string_lossy();
            if let Some(kind) = broad_root(&root, cx.home) {
                let mut f = Finding::new(
                    ids::BRIDGE_BROAD_FILE_ROOT,
                    Severity::High,
                    format!("{name} may write files into {}", kind.describe()),
                )
                .explain(
                    "This paired device may push files into a folder that covers far more than a \
                     drop folder. A compromised or mistaken device could plant files among your \
                     documents or programs. Give it a dedicated, empty folder instead.",
                )
                .about(subject())
                .detail(format!("folder: {root}"))
                .fix(revoke(&id));
                if files.allow_overwrite {
                    f = f.detail("it may also replace existing files");
                }
                out.push(f);
            }
        }

        let powers = powers(&grants);
        if powers.is_empty() {
            continue;
        }
        let (seen_raw, what) = match &last_seen {
            Some(s) => (s.as_str(), "last seen"),
            None => (paired_at.as_str(), "paired and never seen since"),
        };
        let seen = parse_time("Bridge device", &id, seen_raw)?;
        let idle = cx.now - seen;
        if idle > chrono::Duration::days(i64::from(cx.config.dormant_peer_days)) {
            out.push(
                Finding::new(
                    ids::BRIDGE_PEER_DORMANT,
                    Severity::Warn,
                    format!("{name} has not connected for {}", age(idle)),
                )
                .explain(format!(
                    "This device is still paired and may {}, but it has not been seen for a long \
                     time. If it is lost, sold or no longer used, unpair it so its key cannot be \
                     used against this computer.",
                    powers.join(", ")
                ))
                .about(subject())
                .detail(format!("{what} {seen_raw}"))
                .fix(revoke(&id)),
            );
        }
    }
    Ok(out)
}
