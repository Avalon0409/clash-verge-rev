mod catalog;
mod entry;
mod helper;
mod probe;

use crate::{
    cmd::{CmdResult, CommandFailure},
    config::{
        Config, MixedPort,
        profiles::{PROFILE_WRITE_LOCK, record_selection_for_profile},
    },
    core::handle::Handle,
};
use anyhow::{Result, ensure};
use catalog::{NodeRef, Profile};
use futures::{StreamExt as _, stream};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
};
use tauri::ipc::Channel;
use tokio_util::sync::CancellationToken;

struct Active {
    id: u64,
    cancel: CancellationToken,
    done: CancellationToken,
}
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(serde::Serialize)]
pub struct AuditCatalog {
    current: Option<String>,
    profiles: Vec<Profile>,
}
#[tauri::command]
pub async fn list_audit_nodes(profile_uids: Vec<String>) -> CmdResult<AuditCatalog> {
    let profiles = catalog::snapshots(&profile_uids).await.map_err(CommandFailure::plain)?;
    let current = Config::profiles()
        .await
        .data_arc()
        .current
        .as_ref()
        .map(ToString::to_string);
    Ok(AuditCatalog { current, profiles })
}

#[derive(Clone, serde::Serialize)]
#[serde(tag = "kind")]
pub enum AuditEvent {
    Started {
        run_id: u64,
        total: usize,
    },
    NodeFinished {
        run_id: u64,
        node: NodeRef,
        report: Value,
    },
    Finished {
        run_id: u64,
        status: &'static str,
        error: Option<String>,
    },
}

#[tauri::command]
pub async fn start_node_audit(nodes: Vec<NodeRef>, events: Channel<AuditEvent>) -> CmdResult<u64> {
    if nodes.is_empty() {
        return Err("No nodes selected".into());
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let cancel = CancellationToken::new();
    let done = CancellationToken::new();
    {
        let mut active = ACTIVE.lock();
        if active.is_some() {
            return Err("Audit already running".into());
        }
        *active = Some(Active {
            id,
            cancel: cancel.clone(),
            done: done.clone(),
        });
    }
    tauri::async_runtime::spawn(async move {
        let status = tokio::select! {biased;
            ()=cancel.cancelled()=>Ok("cancelled"),
            result=execute(id,nodes,&events)=>result.map(|()|"complete")
        };
        ACTIVE.lock().take();
        done.cancel();
        let _ = events.send(AuditEvent::Finished {
            run_id: id,
            status: status.as_ref().copied().unwrap_or("failed"),
            error: status.err().map(|e| e.to_string()),
        });
    });
    Ok(id)
}

async fn execute(id: u64, nodes: Vec<NodeRef>, events: &Channel<AuditEvent>) -> Result<()> {
    events.send(AuditEvent::Started {
        run_id: id,
        total: nodes.len(),
    })?;
    let mut groups = BTreeMap::new();
    for node in nodes {
        groups
            .entry(node.profile_uid.clone())
            .or_insert_with(Vec::new)
            .push(node);
    }
    let snapshots = catalog::snapshots(&groups.keys().cloned().collect::<Vec<_>>()).await?;
    let cache = tokio::sync::Mutex::new(probe::IpCache::default());
    let db = entry::database().await.ok();
    let gemini_key = read_gemini_key();
    for p in snapshots {
        let nodes = &groups[&p.uid];
        ensure!(
            nodes
                .iter()
                .all(|n| p.revision == n.snapshot_revision && p.nodes.binary_search(&n.node_name).is_ok()),
            "Subscription changed; refresh the catalog"
        );
        for batch in nodes.chunks(24) {
            let helper = helper::launch(&p, batch).await?;
            let dns = helper.dns.as_ref();
            let db = db.as_ref();
            let delay = &helper.delay;
            let password = helper.password.as_str();
            let gemini_key = gemini_key.as_deref();
            let mut results = stream::iter(batch.iter().cloned().zip(helper.ports.clone()).map(|(node, port)| {
                let cache = &cache;
                let mut proxy = &p.proxies[&node.node_name];
                for _ in 0..p.proxies.len() {
                    let Some(next) = proxy
                        .get("dialer-proxy")
                        .and_then(|v| v.as_str())
                        .and_then(|name| p.proxies.get(name))
                    else {
                        break;
                    };
                    proxy = next;
                }
                let server = proxy.get("server").and_then(|v| v.as_str());
                async move {
                    let (report, entry) = tokio::join!(
                        probe::run(port, password, cache, delay, &node.node_name, gemini_key),
                        entry::locate(db, dns, server)
                    );
                    (
                        node,
                        report.map(|mut r| {
                            probe::apply_entry(&mut r, &entry, db.is_some());
                            r
                        }),
                    )
                }
            }))
            .buffer_unordered(5);
            while let Some((node, result)) = results.next().await {
                events.send(AuditEvent::NodeFinished {
                    run_id: id,
                    node,
                    report: result?,
                })?;
            }
        }
    }
    Ok(())
}

async fn stop(id: Option<u64>) -> CmdResult<()> {
    let done = {
        let active = ACTIVE.lock().as_ref().map(|r| (r.id, r.cancel.clone(), r.done.clone()));
        let Some((run_id, cancel, done)) = active else {
            return Ok(());
        };
        if id.is_some_and(|id| id != run_id) {
            return Err("Audit ID changed".into());
        }
        cancel.cancel();
        done
    };
    done.cancelled().await;
    Ok(())
}
pub(crate) fn recover_orphan() -> Result<()> {
    helper::recover(&crate::utils::dirs::app_home_dir()?.join("node-audit-bin"))
}
pub(crate) async fn shutdown() {
    let _ = stop(None).await;
}
fn gemini_key_path() -> Result<std::path::PathBuf> {
    Ok(crate::utils::dirs::app_home_dir()?.join("node-audit-gemini.key"))
}

fn read_gemini_key() -> Option<String> {
    let path = gemini_key_path().ok()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[tauri::command]
pub async fn get_audit_gemini_key_status() -> CmdResult<bool> {
    Ok(read_gemini_key().is_some())
}

#[tauri::command]
pub async fn set_audit_gemini_key(key: Option<String>) -> CmdResult<bool> {
    let path = gemini_key_path().map_err(CommandFailure::plain)?;
    let trimmed = key.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let Some(value) = trimmed else {
        if path.exists() {
            std::fs::remove_file(&path).map_err(|e| CommandFailure::plain(e.to_string()))?;
        }
        return Ok(false);
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| CommandFailure::plain(e.to_string()))?;
    }
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| CommandFailure::plain(e.to_string()))?;
        f.write_all(value.as_bytes())
            .map_err(|e| CommandFailure::plain(e.to_string()))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&path, value.as_bytes()).map_err(|e| CommandFailure::plain(e.to_string()))?;
    }
    Ok(true)
}

#[tauri::command]
pub async fn cancel_node_audit(run_id: u64) -> CmdResult<()> {
    stop(Some(run_id)).await
}

#[tauri::command]
pub async fn select_audit_node(
    expected_profile_uid: String,
    group: Option<String>,
    node_name: String,
) -> CmdResult<Value> {
    let _guard = PROFILE_WRITE_LOCK.lock().await;
    if Config::profiles().await.data_arc().current.as_deref() != Some(expected_profile_uid.as_str()) {
        return Err("Active subscription changed".into());
    }
    let core = Handle::mihomo();
    use tauri_plugin_mihomo::models::ClashMode;
    let (config, proxies) =
        tokio::try_join!(core.get_base_config(), core.get_proxies()).map_err(CommandFailure::plain)?;

    let mut groups = proxies
        .proxies
        .values()
        .filter(|g| {
            matches!(g.proxy_type, tauri_plugin_mihomo::models::ProxyType::Selector)
                && match config.mode {
                    ClashMode::Rule => g.name != "GLOBAL",
                    ClashMode::Global => g.name == "GLOBAL",
                    ClashMode::Direct => false,
                }
                && g.hidden != Some(true)
                && g.all.as_ref().is_some_and(|a| a.contains(&node_name))
        })
        .map(|g| g.name.clone())
        .collect::<Vec<_>>();
    groups.sort();
    let target = match group {
        Some(g) if groups.contains(&g) => g,
        None if groups.len() == 1 => groups[0].clone(),
        None => return Ok(json!({"selected":false,"groups":groups})),
        _ => return Err("Selector membership changed".into()),
    };
    crate::config::profiles::finish_selected_activation().await;
    core.select_node_for_group(&target, &node_name)
        .await
        .map_err(CommandFailure::plain)?;
    record_selection_for_profile(Some(expected_profile_uid.into()), &target, &node_name)
        .await
        .map_err(|e| CommandFailure::coded("AUDIT_SELECTION_NOT_SAVED", e))?;
    crate::cmd::sync_tray_proxy_selection().await?;
    Ok(json!({"selected":true,"groups":[target]}))
}

#[tauri::command]
pub async fn check_local_leak() -> CmdResult<Value> {
    let client = probe::client(MixedPort::effective().await, None).map_err(CommandFailure::plain)?;
    async fn family(client: &reqwest::Client, url: &str, v6: bool) -> Option<String> {
        let r = client.get(url).send().await.ok()?.error_for_status().ok()?;
        let ip = r.text().await.ok()?.trim().parse::<std::net::IpAddr>().ok()?;
        (ip.is_ipv6() == v6).then(|| probe::masked(ip))
    }
    let (v4, v6) = tokio::join!(
        family(&client, "https://api.ipify.org", false),
        family(&client, "https://api6.ipify.org", true)
    );
    Ok(json!({"ipv4":v4,"ipv6":v6,"dns":"unmeasured"}))
}
