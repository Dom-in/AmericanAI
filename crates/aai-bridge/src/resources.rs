//! Resource reporting and node eligibility.
//!
//! A node describes itself with a [`ResourceSnapshot`]. Figures the node could
//! not obtain are reported as unknown (`None`), never guessed, and an unknown
//! figure never satisfies a requirement.

use crate::clock::{Clock, SystemClock};
use crate::error::{BridgeError, BridgeResult};
use crate::protocol::Requirements;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuInfo {
    pub logical_cores: u32,
    /// Average over all cores since the previous sample. `None` on the first
    /// sample, when there is nothing to average over yet.
    pub usage_percent: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryInfo {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskInfo {
    pub mount_point: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: Option<String>,
    pub vram_total_bytes: Option<u64>,
    pub vram_used_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceSnapshot {
    pub at: DateTime<Utc>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
    pub cpu: CpuInfo,
    pub memory: MemoryInfo,
    #[serde(default)]
    pub disks: Vec<DiskInfo>,
    /// `None`: the GPU inventory could not be read. `Some(vec![])`: read, no GPU.
    #[serde(default)]
    pub gpus: Option<Vec<GpuInfo>>,
    /// Supplied by the application ([`NodeInventory`]); opaque to the Bridge.
    #[serde(default)]
    pub toolchains: Vec<String>,
    #[serde(default)]
    pub running_models: Vec<String>,
    #[serde(default)]
    pub running_agents: Vec<String>,
}

/// Produces the node's current resource snapshot.
#[async_trait]
pub trait ResourceProbe: Send + Sync {
    async fn snapshot(&self) -> BridgeResult<ResourceSnapshot>;
}

/// What only the application knows about this machine.
pub trait NodeInventory: Send + Sync {
    /// Installed toolchains, e.g. `rust-1.100`, `node-24`, `msvc-2022`.
    fn toolchains(&self) -> Vec<String>;
    fn running_models(&self) -> Vec<String>;
    fn running_agents(&self) -> Vec<String>;
}

/// A fixed inventory (headless node configured from a file).
#[derive(Debug, Clone, Default)]
pub struct StaticInventory {
    pub toolchains: Vec<String>,
}

impl NodeInventory for StaticInventory {
    fn toolchains(&self) -> Vec<String> {
        self.toolchains.clone()
    }
    fn running_models(&self) -> Vec<String> {
        Vec::new()
    }
    fn running_agents(&self) -> Vec<String> {
        Vec::new()
    }
}

struct SysState {
    system: sysinfo::System,
    last_cpu_sample: Option<Instant>,
}

/// Real probe: CPU, memory, disks and GPUs from the operating system via the
/// `sysinfo` crate; toolchains and running models/agents from the application.
pub struct SysinfoProbe {
    state: Arc<std::sync::Mutex<Option<SysState>>>,
    inventory: Arc<dyn NodeInventory>,
    clock: Arc<dyn Clock>,
}

impl SysinfoProbe {
    pub fn new(inventory: Arc<dyn NodeInventory>) -> Self {
        Self {
            state: Arc::new(std::sync::Mutex::new(None)),
            inventory,
            clock: Arc::new(SystemClock),
        }
    }
}

#[async_trait]
impl ResourceProbe for SysinfoProbe {
    async fn snapshot(&self) -> BridgeResult<ResourceSnapshot> {
        let state = self.state.clone();
        let at = self.clock.now();
        let (toolchains, running_models, running_agents) = (
            self.inventory.toolchains(),
            self.inventory.running_models(),
            self.inventory.running_agents(),
        );
        // sysinfo talks to the OS synchronously; keep it off the async workers.
        tokio::task::spawn_blocking(move || {
            let mut guard = state
                .lock()
                .map_err(|_| BridgeError::Io("resource probe state poisoned".into()))?;
            if guard.is_none() {
                let system = sysinfo::System::new()
                    .map_err(|e| BridgeError::Io(format!("system information: {e}")))?;
                *guard = Some(SysState {
                    system,
                    last_cpu_sample: None,
                });
            }
            let Some(sys) = guard.as_mut() else {
                return Err(BridgeError::Io("resource probe state unavailable".into()));
            };
            sys.system.refresh_memory();
            sys.system.refresh_cpu_usage();
            // CPU usage is a delta between two samples; the first one has no meaning.
            let usage_percent = sys
                .last_cpu_sample
                .is_some_and(|t| t.elapsed() >= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL)
                .then(|| sys.system.global_cpu_usage());
            sys.last_cpu_sample = Some(Instant::now());

            let disks = match sysinfo::Disks::new_with_refreshed_list() {
                Ok(disks) => disks
                    .iter()
                    .map(|d| DiskInfo {
                        mount_point: d.mount_point().display().to_string(),
                        total_bytes: d.total_space(),
                        available_bytes: d.available_space(),
                    })
                    .collect(),
                Err(e) => {
                    tracing::warn!(error = %e, "disk inventory unavailable");
                    Vec::new()
                }
            };
            let gpus = match sysinfo::Gpus::new_with_refreshed_list() {
                Ok(gpus) => Some(
                    gpus.iter()
                        .map(|g| GpuInfo {
                            name: g.model().map(str::to_string),
                            vram_total_bytes: g.total_memory(),
                            vram_used_bytes: g.used_memory(),
                        })
                        .collect(),
                ),
                Err(e) => {
                    tracing::debug!(error = %e, "gpu inventory unavailable; reporting unknown");
                    None
                }
            };
            Ok(ResourceSnapshot {
                at,
                hostname: sysinfo::System::host_name().ok(),
                os: sysinfo::System::long_os_version().ok(),
                cpu: CpuInfo {
                    logical_cores: u32::try_from(sys.system.cpus().len()).unwrap_or(u32::MAX),
                    usage_percent,
                },
                memory: MemoryInfo {
                    total_bytes: sys.system.total_memory(),
                    available_bytes: sys.system.available_memory(),
                },
                disks,
                gpus,
                toolchains,
                running_models,
                running_agents,
            })
        })
        .await
        .map_err(|e| BridgeError::Io(format!("resource probe task: {e}")))?
    }
}

/// The id of an advertised model descriptor: the string itself, or its `id` field.
pub fn model_id(descriptor: &Value) -> Option<&str> {
    descriptor
        .as_str()
        .or_else(|| descriptor.get("id").and_then(Value::as_str))
}

/// Whether a node with this snapshot and these models meets `req`. `Err`
/// carries the first unmet requirement, for display.
pub fn check_requirements(
    snapshot: Option<&ResourceSnapshot>,
    models: &[Value],
    req: &Requirements,
) -> Result<(), String> {
    if let Some(model) = &req.model
        && !models.iter().any(|m| model_id(m) == Some(model.as_str()))
    {
        return Err(format!("model {model} is not served"));
    }
    let needs_snapshot = !req.toolchains.is_empty()
        || req.min_available_memory_bytes.is_some()
        || req.min_vram_bytes.is_some()
        || req.min_available_disk_bytes.is_some();
    if !needs_snapshot {
        return Ok(());
    }
    let Some(s) = snapshot else {
        return Err("no resource report received yet".into());
    };
    if let Some(missing) = req.toolchains.iter().find(|t| !s.toolchains.contains(t)) {
        return Err(format!("toolchain {missing} is not installed"));
    }
    if let Some(min) = req.min_available_memory_bytes
        && s.memory.available_bytes < min
    {
        return Err(format!(
            "available memory {} < required {min}",
            s.memory.available_bytes
        ));
    }
    if let Some(min) = req.min_available_disk_bytes
        && !s.disks.iter().any(|d| d.available_bytes >= min)
    {
        return Err(format!("no disk with {min} bytes available"));
    }
    if let Some(min) = req.min_vram_bytes {
        let Some(gpus) = &s.gpus else {
            return Err("GPU inventory unknown".into());
        };
        // Free VRAM when usage is known, otherwise total; unknown totals never qualify.
        let fits = gpus
            .iter()
            .any(|g| match (g.vram_total_bytes, g.vram_used_bytes) {
                (Some(total), Some(used)) => total.saturating_sub(used) >= min,
                (Some(total), None) => total >= min,
                (None, _) => false,
            });
        if !fits {
            return Err(format!("no GPU with {min} bytes of VRAM"));
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_snapshot() -> ResourceSnapshot {
    ResourceSnapshot {
        at: Utc::now(),
        hostname: Some("node".into()),
        os: None,
        cpu: CpuInfo {
            logical_cores: 8,
            usage_percent: Some(12.5),
        },
        memory: MemoryInfo {
            total_bytes: 32 << 30,
            available_bytes: 16 << 30,
        },
        disks: vec![DiskInfo {
            mount_point: "C:\\".into(),
            total_bytes: 500 << 30,
            available_bytes: 100 << 30,
        }],
        gpus: None,
        toolchains: vec!["rust-1.100".into()],
        running_models: vec![],
        running_agents: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn the_real_probe_reports_plausible_figures_and_no_invented_ones() {
        let probe = SysinfoProbe::new(Arc::new(StaticInventory {
            toolchains: vec!["rust-1.100".into()],
        }));
        let first = probe.snapshot().await.unwrap();
        assert!(first.cpu.logical_cores >= 1);
        assert!(first.memory.total_bytes > 0);
        assert!(first.memory.available_bytes <= first.memory.total_bytes);
        assert_eq!(
            first.cpu.usage_percent, None,
            "a single sample has no CPU usage"
        );
        assert_eq!(first.toolchains, vec!["rust-1.100".to_string()]);
        for d in &first.disks {
            assert!(d.available_bytes <= d.total_bytes);
        }
        // The snapshot survives the wire.
        let json = serde_json::to_string(&first).unwrap();
        assert_eq!(
            serde_json::from_str::<ResourceSnapshot>(&json).unwrap(),
            first
        );
    }

    #[test]
    fn requirements_are_conjunctive_and_unknown_never_satisfies() {
        let mut s = test_snapshot();
        let models = vec![json!({"id": "qwen3:14b", "ctx": 32768}), json!("llama3")];
        let ok = |s: &ResourceSnapshot, r: &Requirements| check_requirements(Some(s), &models, r);

        assert!(ok(&s, &Requirements::default()).is_ok());
        assert!(check_requirements(None, &[], &Requirements::default()).is_ok());
        assert!(
            ok(
                &s,
                &Requirements {
                    toolchains: vec!["rust-1.100".into()],
                    ..Default::default()
                }
            )
            .is_ok()
        );
        assert!(
            ok(
                &s,
                &Requirements {
                    toolchains: vec!["rust-1.100".into(), "node-24".into()],
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            ok(
                &s,
                &Requirements {
                    model: Some("qwen3:14b".into()),
                    ..Default::default()
                }
            )
            .is_ok()
        );
        assert!(
            ok(
                &s,
                &Requirements {
                    model: Some("llama3".into()),
                    ..Default::default()
                }
            )
            .is_ok()
        );
        assert!(
            ok(
                &s,
                &Requirements {
                    model: Some("gpt".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            ok(
                &s,
                &Requirements {
                    min_available_memory_bytes: Some(64 << 30),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            ok(
                &s,
                &Requirements {
                    min_available_disk_bytes: Some(50 << 30),
                    ..Default::default()
                }
            )
            .is_ok()
        );

        let vram = Requirements {
            min_vram_bytes: Some(8 << 30),
            ..Default::default()
        };
        assert!(
            ok(&s, &vram).is_err(),
            "unknown GPU inventory must not satisfy a VRAM minimum"
        );
        s.gpus = Some(vec![GpuInfo {
            name: None,
            vram_total_bytes: None,
            vram_used_bytes: None,
        }]);
        assert!(
            ok(&s, &vram).is_err(),
            "unknown VRAM must not satisfy a VRAM minimum"
        );
        s.gpus = Some(vec![GpuInfo {
            name: None,
            vram_total_bytes: Some(24 << 30),
            vram_used_bytes: Some(20 << 30),
        }]);
        assert!(ok(&s, &vram).is_err(), "only 4 GiB free");
        s.gpus = Some(vec![GpuInfo {
            name: None,
            vram_total_bytes: Some(24 << 30),
            vram_used_bytes: None,
        }]);
        assert!(ok(&s, &vram).is_ok());
        // Anything that needs figures fails without a report.
        assert!(check_requirements(None, &models, &vram).is_err());
    }
}
