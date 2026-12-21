//! Accounts whose models run on another computer of the owner's, reached over
//! the Bridge (`aai-bridge`).
//!
//! Such an account has no address and no key here. It exists as long as the
//! device is paired: it is added and removed with the pairing, not on the
//! accounts pages. The gateway does not know the Bridge; the application
//! hands it a [`PairedDevices`].

use super::*;
use crate::provider::ProviderResult;
use async_trait::async_trait;

/// Reaches the models of paired devices. An account id names the device.
#[async_trait]
pub trait PairedDevices: Send + Sync {
    async fn list_models(&self, account: AccountId) -> ProviderResult<Vec<ModelInfo>>;

    async fn chat(&self, account: AccountId, req: &ChatRequest) -> ProviderResult<ChatResponse>;
}

const MANAGED_BY_PAIRING: &str = "this account belongs to a paired computer and has no key or address; add and remove it on the Bridge Network page";

pub(super) struct PairedDeviceProvider {
    pub(super) devices: Arc<dyn PairedDevices>,
    pub(super) account: AccountId,
}

#[async_trait]
impl ModelProvider for PairedDeviceProvider {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        self.devices.list_models(self.account).await
    }

    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        self.devices.chat(self.account, req).await
    }

    /// The device sends its answer in one piece.
    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        let response = self.chat(req).await?;
        Ok(futures::stream::iter([Ok(StreamEvent::Completed { response })]).boxed())
    }
}

impl Gateway {
    /// How requests to [`ProviderKind::PairedDevice`] accounts travel. Until
    /// this is set they fail as "not connected".
    pub fn set_paired_devices(&self, devices: Arc<dyn PairedDevices>) {
        *self.inner.devices.write() = Some(devices);
    }

    pub(super) fn paired_devices(&self) -> Result<Arc<dyn PairedDevices>, ProviderError> {
        self.inner
            .devices
            .read()
            .clone()
            .ok_or_else(|| ProviderError::device_offline("the Bridge is not running"))
    }

    /// Add the account standing for a paired device, switched on. One that
    /// exists is left as the owner set it, unless `switch_on`.
    pub async fn put_device_account(
        &self,
        id: AccountId,
        name: &str,
        switch_on: bool,
    ) -> Result<ProviderAccount, GatewayError> {
        let now = aai_core::now();
        if let Some(mut a) = self.inner.accounts.get(id).await? {
            own_device(&a)?;
            if switch_on && !a.enabled {
                a.enabled = true;
                self.inner.accounts.update(&a).await?;
                self.account_changed(&a, EventKind::AccountUpdated, "Switched on");
            }
            return Ok(a);
        }
        let account = ProviderAccount {
            id,
            provider: ProviderKind::PairedDevice,
            display_name: name.trim().to_string(),
            auth_method: AuthMethod::None,
            base_url: None,
            has_secret: false,
            account_group: None,
            priority: 100,
            enabled: true,
            monthly_limit_usd: None,
            default_model: None,
            health: AccountHealth::default(),
            created_at: now,
            updated_at: now,
        };
        self.inner.accounts.insert(&account).await?;
        self.account_changed(&account, EventKind::AccountConnected, "Connected");
        Ok(account)
    }

    /// Switch off, or with `forget` remove, the account of a paired device.
    /// No-op when there is none.
    pub async fn drop_device_account(
        &self,
        id: AccountId,
        forget: bool,
    ) -> Result<(), GatewayError> {
        let Some(mut a) = self.inner.accounts.get(id).await? else {
            return Ok(());
        };
        own_device(&a)?;
        if forget {
            self.inner.accounts.delete(id).await?;
            self.account_changed(&a, EventKind::AccountRemoved, "Removed");
        } else if a.enabled {
            a.enabled = false;
            self.inner.accounts.update(&a).await?;
            self.account_changed(&a, EventKind::AccountUpdated, "Switched off");
        }
        Ok(())
    }

    fn account_changed(&self, a: &ProviderAccount, kind: EventKind, what: &str) {
        self.inner.providers.write().remove(&a.id);
        self.inner.bus.publish(Event::new(
            kind,
            format!("{what} \"{}\"", a.display_name),
            json!({"account_id": a.id, "provider": a.provider}),
        ));
    }

    /// A key or an address has no meaning for a paired device.
    pub(super) fn check_device_patch(
        a: &ProviderAccount,
        patch: &AccountPatch,
    ) -> Result<(), GatewayError> {
        if a.provider == ProviderKind::PairedDevice
            && (patch.base_url.is_some() || patch.api_key.is_some())
        {
            return Err(GatewayError::Invalid(MANAGED_BY_PAIRING.into()));
        }
        Ok(())
    }

    pub(super) fn check_device_removal(a: &ProviderAccount) -> Result<(), GatewayError> {
        if a.provider == ProviderKind::PairedDevice {
            return Err(GatewayError::Invalid(MANAGED_BY_PAIRING.into()));
        }
        Ok(())
    }
}

fn own_device(a: &ProviderAccount) -> Result<(), GatewayError> {
    if a.provider == ProviderKind::PairedDevice {
        Ok(())
    } else {
        Err(GatewayError::Invalid(format!(
            "account {} is not a paired device",
            a.id
        )))
    }
}
