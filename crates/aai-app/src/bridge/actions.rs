//! What the owner can do on the Bridge Network page. Every change needs a
//! signed-in person who may manage devices, and is audited before it happens.

use super::lifecycle::free_port;
use super::*;
use crate::AppCore;
use aai_bridge::grants::GrantSet;
use aai_bridge::net::{is_allowed, parse_address};
use aai_bridge::pairing::PairingTicket;
use aai_bridge::peers::{PeerRecord, PeerRole, PeerStatus};
use aai_bridge::transport::noise::{NoiseConfig, connect};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Resource};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::time::Duration;

/// As long as the Bridge keeps a code (`PairingConfig::code_ttl`).
const CODE_TTL: Duration = Duration::from_secs(600);
/// Between the address and the ticket in the text the owner copies.
const SEPARATOR: char = '/';

/// The text to paste on the other computer. Shown once and never stored.
#[derive(Clone, Serialize)]
pub struct PairingCode {
    pub code: String,
    pub expires_at: DateTime<Utc>,
}

impl std::fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PairingCode(<redacted>, until {})", self.expires_at)
    }
}

/// Why pasting a code did not link the computers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinFailure {
    /// Not a pairing code, or not all of it.
    NotACode,
    /// The code was made on this very computer.
    OwnCode,
    /// This computer is linked to a main one already.
    AlreadyLinked,
    /// Nothing answers at the address in the code.
    NotReachable,
    /// The other computer did not take the code: used, expired or replaced.
    CodeRefused,
    /// Something else answers there. The code was not sent.
    AnotherComputer,
    /// One of the two needs an update.
    Version,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum JoinOutcome {
    /// Linked; allowed nothing until the owner compared the numbers.
    Linked {
        main: DeviceId,
    },
    Failed {
        why: JoinFailure,
    },
}

/// What the owner can allow a paired computer, one by one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgePermission {
    /// A main computer: use the models on this one. Another computer: its
    /// models are used by the companies here.
    Models,
    /// Reports of name, processor, memory and disk use.
    Reports,
    /// Another computer: it may be given tasks of the companies here. A main
    /// computer is allowed it by [`AppCore::bridge_work_allow`] only, which
    /// says where and with what; here it can be taken away.
    Tasks,
}

impl BridgePermission {
    fn set(self, grants: &mut GrantSet, allowed: bool) {
        match self {
            Self::Models => grants.serve_inference = allowed,
            Self::Reports => grants.report_resources = allowed,
            Self::Tasks => grants.run_tasks = allowed,
        }
    }
}

impl AppCore {
    pub(super) async fn may_pair(
        &self,
        actor: &Actor,
        device: Option<DeviceId>,
        what: Value,
    ) -> CoreResult<()> {
        self.security
            .require_and_record(actor, Action::DevicePair, &Resource::Device(device), what)
            .await?;
        Ok(())
    }

    /// Closing something needs the same right as removing a computer, and
    /// never the password again: that must not stand in the way.
    pub(super) async fn may_close(
        &self,
        actor: &Actor,
        device: Option<DeviceId>,
        what: Value,
    ) -> CoreResult<()> {
        self.security
            .require_and_record(actor, Action::DeviceRevoke, &Resource::Device(device), what)
            .await?;
        Ok(())
    }

    pub(super) fn not_during_stop(&self) -> CoreResult<()> {
        if self.is_stopped() {
            return Err(CoreError::Conflict(
                "the emergency stop is on; release it before linking computers".into(),
            ));
        }
        Ok(())
    }

    pub(super) async fn bridge_peer(&self, id: DeviceId) -> CoreResult<PeerRecord> {
        let peer = self.bridge_peers().get(id).await?;
        peer.filter(|p| p.status == PeerStatus::Active)
            .ok_or_else(|| CoreError::not_found("paired computer", id))
    }

    /// Let other computers connect to this one, on this address and no other.
    pub async fn bridge_accept_computers(&self, actor: &Actor, ip: Ipv4Addr) -> CoreResult<()> {
        self.not_during_stop()?;
        if !is_allowed(ip) {
            return Err(CoreError::Invalid(format!(
                "{ip} is not an address in a home network"
            )));
        }
        self.may_pair(
            actor,
            None,
            json!({ "change": "accept_computers", "address": ip }),
        )
        .await?;
        let _change = self.bridge.change.lock().await;
        let mut s = self.bridge_settings().await?;
        s.on = true;
        s.address = Some(ip);
        // The other computers remember the port, so it is kept.
        if s.port.is_some() {
            self.save_bridge_settings(&s).await?;
            return self.bridge_apply().await;
        }
        for _ in 0..PORTS_TRIED {
            let port = free_port(ip)
                .await
                .ok_or_else(|| CoreError::Conflict(format!("no free port was found on {ip}")))?;
            s.port = Some(port);
            self.save_bridge_settings(&s).await?;
            self.bridge_apply().await?;
            // Another program can take it between the look and the use.
            if self.bridge.parts().problem != Some(BridgeProblem::PortInUse) {
                break;
            }
        }
        Ok(())
    }

    /// The main switch. Off closes the port and every connection at once and
    /// keeps the pairings.
    pub async fn bridge_set_on(&self, actor: &Actor, on: bool) -> CoreResult<()> {
        if on {
            self.not_during_stop()?;
            self.may_pair(actor, None, json!({ "change": "switch_on" }))
                .await?;
        } else {
            self.may_close(actor, None, json!({ "change": "switch_off" }))
                .await?;
            // Not behind `change`: a pairing under way may hold it for a while.
            self.bridge.shut(false);
        }
        {
            let _change = self.bridge.change.lock().await;
            let mut s = self.bridge_settings().await?;
            s.on = on;
            self.save_bridge_settings(&s).await?;
            self.bridge_apply().await?;
        }
        // Only once "off" is saved: a task that cannot come back must not
        // keep the Bridge on.
        if !on && let Err(e) = self.take_back_left(true).await {
            tracing::error!(error = %e, "tasks on linked computers could not be taken back");
        }
        Ok(())
    }

    /// Make the one code that links one computer to this one. An earlier,
    /// unused code stops working.
    pub async fn bridge_new_code(&self, actor: &Actor) -> CoreResult<PairingCode> {
        self.not_during_stop()?;
        self.may_pair(actor, None, json!({ "change": "new_code" }))
            .await?;
        let _change = self.bridge.change.lock().await;
        let listening = self.bridge.parts().listening.as_ref().map(|l| l.address);
        let (Some(address), Some(engine)) = (listening, self.bridge.engine_if_built()) else {
            return Err(CoreError::Conflict(
                "other computers cannot reach this one right now".into(),
            ));
        };
        self.withdraw_code(&engine).await?;
        // Whatever it is used for later, it starts with the least.
        let ticket = engine
            .hub
            .create_pairing_ticket(GrantSet::default())
            .await?;
        let expires_at = Utc::now() + CODE_TTL;
        self.bridge.parts().code = Some((ticket.code_id.clone(), expires_at));
        Ok(PairingCode {
            code: format!("{address}{SEPARATOR}{}", ticket.encode()),
            expires_at,
        })
    }

    pub async fn bridge_cancel_code(&self, actor: &Actor) -> CoreResult<()> {
        self.may_close(actor, None, json!({ "change": "cancel_code" }))
            .await?;
        let _change = self.bridge.change.lock().await;
        match self.bridge.engine_if_built() {
            Some(engine) => self.withdraw_code(&engine).await,
            None => Ok(()),
        }
    }

    async fn withdraw_code(&self, engine: &Engine) -> CoreResult<()> {
        let old = self.bridge.parts().code.take();
        if let Some((id, _)) = old {
            engine.hub.cancel_pairing_ticket(&id).await?;
        }
        Ok(())
    }

    /// Link this computer to the main one that made `code`.
    pub async fn bridge_join(&self, actor: &Actor, code: &str) -> CoreResult<JoinOutcome> {
        self.not_during_stop()?;
        self.may_pair(actor, None, json!({ "change": "join" }))
            .await?;
        let failed = |why| Ok(JoinOutcome::Failed { why });
        let Some((address, ticket)) = read_code(code) else {
            return failed(JoinFailure::NotACode);
        };
        let _change = self.bridge.change.lock().await;
        if self.bridge_main().await?.is_some() {
            return failed(JoinFailure::AlreadyLinked);
        }
        let engine = self.bridge_engine().await?;
        if ticket.hub_key == engine.identity.public_key {
            return failed(JoinFailure::OwnCode);
        }
        engine.node.allow_again();
        if self.is_stopped() {
            self.bridge.shut(true);
        }
        let paired = async {
            let key = engine.identity.private_key();
            let connection = connect(
                &address.to_string(),
                key,
                Some(ticket.hub_key),
                &NoiseConfig::default(),
            )
            .await?;
            engine
                .node
                .pair(Box::new(connection), &ticket, GrantSet::default())
                .await
        }
        .await;
        let main = match paired {
            Ok(main) => main,
            Err(e) => {
                tracing::info!(error = %e, "linking to a main computer failed");
                engine.node.stop_now();
                return match e {
                    BridgeError::PeerKeyMismatch => failed(JoinFailure::AnotherComputer),
                    BridgeError::VersionMismatch { .. } => failed(JoinFailure::Version),
                    BridgeError::Pairing(_)
                    | BridgeError::Rejected(_)
                    | BridgeError::Revoked
                    | BridgeError::UnknownDevice => failed(JoinFailure::CodeRefused),
                    BridgeError::Storage(_) | BridgeError::Halted | BridgeError::Internal(_) => {
                        Err(e.into())
                    }
                    _ => failed(JoinFailure::NotReachable),
                };
            }
        };
        engine
            .node
            .set_hub_address(main, &address.to_string())
            .await?;
        let mut s = self.bridge_settings().await?;
        if !s.on {
            // Linking to a main computer needs no port here, and must not
            // open one that the owner had closed.
            s.address = None;
        }
        s.on = true;
        self.save_bridge_settings(&s).await?;
        self.bridge_apply().await?;
        Ok(JoinOutcome::Linked { main })
    }

    /// The owner saw the same number on both screens. Has to be done on both.
    pub async fn bridge_confirm(&self, actor: &Actor, id: DeviceId) -> CoreResult<()> {
        self.not_during_stop()?;
        let peer = self.bridge_peer(id).await?;
        self.may_pair(
            actor,
            Some(id),
            json!({ "change": "confirm", "name": peer.name, "key": peer.public_key.fingerprint() }),
        )
        .await?;
        let _change = self.bridge.change.lock().await;
        let engine = self.bridge_engine().await?;
        match peer.role {
            PeerRole::Node => engine.hub.confirm_device(id).await?,
            PeerRole::Hub => engine.node.confirm_hub(id).await?,
        };
        self.bridge.parts().numbers.remove(&id);
        Ok(())
    }

    /// One permission of one computer. Taking it away also ends what is
    /// running under it.
    pub async fn bridge_set_permission(
        &self,
        actor: &Actor,
        id: DeviceId,
        permission: BridgePermission,
        allowed: bool,
    ) -> CoreResult<()> {
        let peer = self.bridge_peer(id).await?;
        if !peer.is_trusted() {
            return Err(CoreError::Conflict(
                "compare the numbers on both computers and confirm first".into(),
            ));
        }
        if allowed && permission == BridgePermission::Tasks && peer.role == PeerRole::Hub {
            return Err(CoreError::Invalid(
                "choose the folder and the model for its tasks first".into(),
            ));
        }
        let what = json!({ "change": "permission", "name": peer.name,
                           "permission": permission, "allowed": allowed });
        if allowed {
            self.may_pair(actor, Some(id), what).await?;
        } else {
            self.may_close(actor, Some(id), what).await?;
        }
        let _change = self.bridge.change.lock().await;
        let engine = self.bridge_engine().await?;
        // Read again: another permission may have changed meanwhile.
        let mut grants = self.bridge_peer(id).await?.grants;
        permission.set(&mut grants, allowed);
        match peer.role {
            PeerRole::Node => {
                engine.hub.set_grants(id, grants).await?;
                if permission == BridgePermission::Models {
                    self.sync_device_account(id, allowed).await;
                }
            }
            PeerRole::Hub => engine.node.set_hub_grants(id, grants).await?,
        }
        Ok(())
    }

    /// The main computer is at another address now. Its key stays the same,
    /// so a wrong address leads nowhere.
    pub async fn bridge_set_main_address(&self, actor: &Actor, address: &str) -> CoreResult<()> {
        self.not_during_stop()?;
        let address = parse_address(address)?.to_string();
        let main = self
            .bridge_main()
            .await?
            .ok_or_else(|| CoreError::Conflict("no main computer is linked".into()))?;
        self.may_pair(
            actor,
            Some(main.device_id),
            json!({ "change": "address", "name": main.name,
                    "before": main.address, "after": address }),
        )
        .await?;
        let _change = self.bridge.change.lock().await;
        let engine = self.bridge_engine().await?;
        engine
            .node
            .set_hub_address(main.device_id, &address)
            .await?;
        self.bridge.parts().dialing = None;
        // A session at the old address would be kept otherwise.
        engine.node.stop_now();
        self.bridge_apply().await
    }

    /// Remove a computer. Its connection is cut first, before anything that
    /// could fail or wait.
    pub async fn bridge_remove(&self, actor: &Actor, id: DeviceId) -> CoreResult<()> {
        let peer = self.bridge_peer(id).await?;
        let what = json!({ "change": "remove", "name": peer.name,
                           "key": peer.public_key.fingerprint() });
        self.may_close(actor, Some(id), what).await?;
        if peer.role == PeerRole::Hub {
            self.bridge.parts().dialing = None;
        }
        match self.bridge.engine_if_built() {
            Some(engine) => match peer.role {
                PeerRole::Node => {
                    engine.hub.revoke_device(id).await?;
                    engine.hub.forget_device(id).await?;
                }
                PeerRole::Hub => {
                    engine.node.revoke_hub(id).await?;
                    engine.node.forget_hub(id).await?;
                }
            },
            // Not opened since the start, so nothing is connected.
            None => {
                self.bridge_peers().forget(id).await?;
            }
        }
        {
            let mut parts = self.bridge.parts();
            parts.numbers.remove(&id);
            if peer.role == PeerRole::Hub {
                parts.main_problem = None;
            }
        }
        self.sync_device_account(id, false).await;
        Ok(())
    }

    /// Throw away this computer's Bridge identity and every pairing: the way
    /// out when its key is lost. Everything has to be linked again.
    pub async fn bridge_start_over(&self, actor: &Actor) -> CoreResult<()> {
        self.may_close(actor, None, json!({ "change": "start_over" }))
            .await?;
        self.bridge.shut(false);
        let _change = self.bridge.change.lock().await;
        self.bridge.shut(false);
        self.save_bridge_settings(&BridgeSettings::default())
            .await?;
        let paired = self.bridge_peers().list(PeerRole::Node).await?;
        {
            let mut parts = self.bridge.parts();
            parts.engine = None;
            parts.problem = None;
            parts.main_problem = None;
            parts.numbers.clear();
        }
        DeviceIdentity::reset(&self.db, &Keys(self.secrets.clone())).await?;
        for device in paired {
            self.sync_device_account(device.device_id, false).await;
        }
        Ok(())
    }
}

/// `ip:port/AAIB1-…`, as [`AppCore::bridge_new_code`] writes it.
fn read_code(text: &str) -> Option<(SocketAddr, PairingTicket)> {
    let (address, ticket) = text.trim().split_once(SEPARATOR)?;
    Some((
        parse_address(address).ok()?,
        PairingTicket::parse(ticket).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_code_with_a_home_address_is_read() {
        let hub = DeviceIdentity::ephemeral("main").unwrap();
        let clock = Arc::new(aai_bridge::clock::SystemClock);
        let ticket = aai_bridge::pairing::PairingManager::new(clock, Default::default())
            .create(hub.public_key, GrantSet::default())
            .unwrap()
            .encode();
        let (address, read) = read_code(&format!(" 192.168.1.5:47873/{ticket}\n")).unwrap();
        assert_eq!(address.port(), 47873);
        assert_eq!(read.hub_key, hub.public_key);
        for bad in [
            ticket.clone(),
            format!("8.8.8.8:47873/{ticket}"),
            format!("example.com:47873/{ticket}"),
            format!("192.168.1.5:47873/{}", &ticket[..ticket.len() - 3]),
            String::new(),
        ] {
            assert!(read_code(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_code_is_not_printed() {
        let code = PairingCode {
            code: "192.168.1.5:47873/AAIB1-SECRET".into(),
            expires_at: Utc::now(),
        };
        assert!(!format!("{code:?}").contains("SECRET"));
    }
}
