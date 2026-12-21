//! A paired computer's models as an account of the gateway, so that every
//! place that chooses a model can use them like any other.

use super::*;
use crate::AppCore;
use aai_bridge::peers::PeerStatus;
use aai_core::{CoreError, CoreResult};
use aai_workforce::device_account_id;

impl AppCore {
    /// Make the account match the pairing: there while the owner uses the
    /// computer's models, switched off when they turned that off, gone with
    /// the computer. `switch_on`: the owner has just allowed it.
    pub(super) async fn sync_device_account(&self, device: DeviceId, switch_on: bool) {
        if let Err(e) = self.try_sync_device_account(device, switch_on).await {
            tracing::error!(%device, error = %e, "the account of a paired computer could not be updated");
        }
    }

    async fn try_sync_device_account(&self, device: DeviceId, switch_on: bool) -> CoreResult<()> {
        let account = device_account_id(device);
        let peer = self.bridge_peers().get(device).await?;
        let Some(peer) = peer.filter(|p| p.status == PeerStatus::Active) else {
            return Ok(self.gateway.drop_device_account(account, true).await?);
        };
        if !peer.is_trusted() || !peer.grants.serve_inference {
            return Ok(self.gateway.drop_device_account(account, false).await?);
        }
        self.gateway
            .put_device_account(account, &peer.name, switch_on)
            .await?;
        let online = self
            .bridge
            .engine_if_built()
            .is_some_and(|e| e.hub.is_online(device));
        if online {
            self.discover_and_catalog(account).await?;
        }
        Ok(())
    }

    /// A computer that was away was put aside for a while; it is not now.
    pub(super) async fn device_account_is_back(&self, device: DeviceId) {
        let account = device_account_id(device);
        if self.gateway.account(account).await.is_err() {
            return; // its models are not in use
        }
        let back = async {
            self.gateway.reset_health(account).await?;
            self.router
                .clear_account_breakers(account)
                .await
                .map_err(CoreError::from)
        };
        if let Err(e) = back.await {
            tracing::warn!(%device, error = %e, "a paired computer is back but could not be put to use yet");
        }
    }
}
