//! Headless Bridge node.
//!
//! ```text
//! aai-bridge-node --config <node.json> --data-dir <dir> [--pair <ticket>]
//! ```
//!
//! * `--config`: JSON file, see [`FileConfig`].
//! * `--data-dir`: where the node keeps its SQLite database (`bridge-node.db`).
//!   The device private key is NOT kept there; it lives in the OS credential
//!   store (Windows Credential Manager).
//! * `--pair`: pair with the hub that issued this one-time ticket, then stay
//!   connected. Without it the node reconnects to the hub it is already
//!   paired with.
//!
//! This binary reports resources, answers log requests with nothing, and
//! accepts files when a `file_root` is configured. It has no task executor
//! and no inference backend, so task offers are declined and inference
//! requests are refused: remote work only happens in a process that links a
//! real `TaskExecutor`, never by default. Ctrl+C disconnects cleanly.

use aai_bridge::app::CancelHandle;
use aai_bridge::grants::{FileGrant, GrantSet};
use aai_bridge::identity::{DeviceIdentity, OsKeyStore};
use aai_bridge::node::{BridgeNode, NodeConfig};
use aai_bridge::pairing::PairingTicket;
use aai_bridge::peers::PeerStatus;
use aai_bridge::resources::{StaticInventory, SysinfoProbe};
use aai_bridge::transport::noise::{self, NoiseConfig, NoiseTcpDialer};
use aai_bridge::{BridgeError, BridgeResult};
use aai_storage::Db;
use serde::Deserialize;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

/// Name under which the device key is filed in the OS credential store. It keeps the old
/// product name so that nodes paired before the rename to RivoBot keep their key.
const KEYSTORE_SERVICE: &str = "AmericanAI Bridge Node"; // rebrand:keep: stored key

/// Contents of the `--config` file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    /// `host:port` of the hub's Bridge listener.
    hub_addr: String,
    /// Name shown to the hub operator. Used when the identity is first created.
    device_name: String,
    /// Toolchains to advertise in resource reports (for example `"rust"`).
    #[serde(default)]
    toolchains: Vec<String>,
    /// If set, the hub may send files into this existing directory.
    #[serde(default)]
    file_root: Option<PathBuf>,
    /// Largest file accepted, in bytes. Only meaningful with `file_root`.
    #[serde(default = "default_max_file_bytes")]
    max_file_bytes: u64,
    /// Whether the hub may replace existing files under `file_root`.
    #[serde(default)]
    allow_overwrite: bool,
}

fn default_max_file_bytes() -> u64 {
    64 * 1024 * 1024
}

struct Args {
    config: PathBuf,
    data_dir: PathBuf,
    ticket: Option<String>,
}

const USAGE: &str =
    "usage: aai-bridge-node --config <node.json> --data-dir <dir> [--pair <ticket>]";

fn parse_args(mut raw: impl Iterator<Item = String>) -> Result<Args, String> {
    let (mut config, mut data_dir, mut ticket) = (None, None, None);
    while let Some(flag) = raw.next() {
        let mut value = || raw.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--config" => config = Some(PathBuf::from(value()?)),
            "--data-dir" => data_dir = Some(PathBuf::from(value()?)),
            "--pair" => ticket = Some(value()?),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        config: config.ok_or("--config is required")?,
        data_dir: data_dir.ok_or("--data-dir is required")?,
        ticket,
    })
}

/// What this node lets its hub do: resource reports always, file transfer
/// only into an explicitly configured directory.
fn hub_grants(config: &FileConfig) -> GrantSet {
    match &config.file_root {
        Some(root) => GrantSet::default().with_file_transfer(FileGrant {
            root: root.clone(),
            max_file_bytes: config.max_file_bytes,
            allow_overwrite: config.allow_overwrite,
        }),
        None => GrantSet::default(),
    }
}

async fn run(args: Args) -> BridgeResult<()> {
    let shown = args.config.display();
    let text = tokio::fs::read_to_string(&args.config)
        .await
        .map_err(|e| BridgeError::Invalid(format!("cannot read config {shown}: {e}")))?;
    let config: FileConfig = serde_json::from_str(&text)
        .map_err(|e| BridgeError::Invalid(format!("config {shown}: {e}")))?;
    if let Some(root) = &config.file_root
        && !root.is_dir()
    {
        return Err(BridgeError::Invalid(format!(
            "file_root {} is not an existing directory",
            root.display()
        )));
    }

    let db = Db::open(&args.data_dir.join("bridge-node.db")).await?;
    let keys = OsKeyStore::new(KEYSTORE_SERVICE);
    let identity = DeviceIdentity::load_or_create(&db, &keys, &config.device_name).await?;
    eprintln!(
        "device {} key fingerprint {}",
        identity.device_id,
        identity.public_key.fingerprint()
    );

    let inventory = Arc::new(StaticInventory {
        toolchains: config.toolchains.clone(),
    });
    let node = BridgeNode::builder(db, identity.clone())
        .resource_probe(Arc::new(SysinfoProbe::new(inventory.clone())))
        .inventory(inventory)
        // No screen here to compare a check number on: whoever starts this
        // with `--pair` chose the hub, whose key the code names.
        .config(NodeConfig {
            confirm_pairing: false,
            ..NodeConfig::default()
        })
        .build()
        .await?;

    let noise_config = NoiseConfig::default();
    let hub_key = match &args.ticket {
        Some(text) => {
            let ticket = PairingTicket::parse(text)?;
            let connection = noise::connect(
                &config.hub_addr,
                identity.private_key(),
                Some(ticket.hub_key),
                &noise_config,
            )
            .await?;
            let hub = node
                .pair(Box::new(connection), &ticket, hub_grants(&config))
                .await?;
            eprintln!("paired with hub {hub}");
            // Pairing ends in a live session; the run loop below owns
            // reconnection, so hand over from a clean state.
            node.disconnect().await;
            ticket.hub_key
        }
        None => {
            let hub = node
                .hubs()
                .await?
                .into_iter()
                .find(|h| h.status == PeerStatus::Active)
                .ok_or_else(|| {
                    BridgeError::Invalid(
                        "not paired with any hub; run once with --pair <ticket>".into(),
                    )
                })?;
            // Config changes to the file grant take effect on restart.
            node.set_hub_grants(hub.device_id, hub_grants(&config))
                .await?;
            hub.public_key
        }
    };

    let (cancel, shutdown) = CancelHandle::new();
    tokio::spawn(async move {
        match tokio::signal::ctrl_c().await {
            Ok(()) => eprintln!("shutting down"),
            Err(e) => eprintln!("cannot listen for Ctrl+C ({e}); shutting down"),
        }
        cancel.cancel();
    });

    let mut events = node.subscribe();
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => eprintln!("{event:?}"),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    eprintln!("({n} events skipped)")
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let dialer = Arc::new(NoiseTcpDialer {
        addr: config.hub_addr.clone(),
        private: identity.private_key().clone(),
        hub_key,
        config: noise_config,
    });
    node.run(dialer, shutdown).await
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("aai-bridge-node: {e}");
            ExitCode::FAILURE
        }
    }
}
