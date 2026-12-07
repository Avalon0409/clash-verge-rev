use crate::{config::Config, utils::dirs};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;

#[derive(Clone, Deserialize, Serialize)]
pub struct NodeRef {
    pub profile_uid: String,
    pub node_name: String,
    pub snapshot_revision: String,
}

#[derive(Serialize)]
pub struct Profile {
    pub uid: String,
    pub name: String,
    pub revision: String,
    pub nodes: Vec<String>,
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub proxies: BTreeMap<String, Value>,
}

pub async fn snapshots(uids: &[String]) -> Result<Vec<Profile>> {
    let mut profiles = (**Config::profiles().await.data_arc()).clone();
    let items = profiles.items.clone().unwrap_or_default();
    let root = dirs::app_home_dir()?.canonicalize()?;
    let mut result = Vec::new();
    for item in items {
        let Some(uid) = item.uid else { continue };
        if !matches!(item.itype.as_deref(), Some("remote" | "local"))
            || !uids.is_empty() && !uids.iter().any(|u| u == uid.as_str())
        {
            continue;
        }
        profiles.current = Some(uid.clone());
        let mut profile = Profile {
            uid: uid.to_string(),
            name: item.name.unwrap_or(uid).to_string(),
            nodes: vec![],
            revision: String::new(),
            warnings: vec![],
            proxies: BTreeMap::new(),
        };
        if let Ok((mut config, ..)) = crate::enhance::enhance_profile(&profiles, false).await {
            crate::core::runtime_bundle::resolve_provider_path_conflicts(&mut config, &root)?;
            let mut entries = config
                .get("proxies")
                .and_then(Value::as_sequence)
                .cloned()
                .unwrap_or_default();
            for (_, provider) in config
                .get("proxy-providers")
                .and_then(Value::as_mapping)
                .into_iter()
                .flatten()
            {
                let mut payload = None;
                let path = provider
                    .get("path")
                    .and_then(Value::as_str)
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        use md5::{Digest as _, Md5};
                        let url = provider.get("url")?.as_str()?;
                        Some(std::path::PathBuf::from("proxies").join(format!("{:x}", Md5::digest(url.as_bytes()))))
                    });
                if provider.get("type").and_then(Value::as_str) != Some("inline")
                    && let Some(path) = path
                    && let Ok(path) = root.join(path).canonicalize()
                    && path.starts_with(&root)
                    && let Ok(bytes) = tokio::fs::read(path).await
                    && let Ok(data) = serde_yaml_ng::from_slice::<Value>(&bytes)
                {
                    payload = data.get("proxies").and_then(Value::as_sequence).cloned();
                }
                if let Some(nodes) = payload.or_else(|| provider.get("payload").and_then(Value::as_sequence).cloned()) {
                    match provider_nodes(provider, nodes) {
                        Ok(nodes) => entries.extend(nodes),
                        Err(_) => profile.warnings.push("providerOptions".into()),
                    }
                } else {
                    profile.warnings.push("missingProvider".into());
                }
            }
            let mut duplicates = std::collections::HashSet::new();
            for mut entry in entries {
                if let Some(map) = entry.as_mapping_mut() {
                    map.remove("interface-name");
                }
                if let Some(name) = entry.get("name").and_then(Value::as_str).map(str::to_owned)
                    && profile.proxies.insert(name.clone(), entry).is_some()
                {
                    duplicates.insert(name);
                }
            }
            if !duplicates.is_empty() {
                profile.warnings.push("duplicate".into());
            }
            profile.proxies.retain(|name, _| !duplicates.contains(name));
            for (name, proxy) in &profile.proxies {
                if matches!(
                    proxy.get("type").and_then(Value::as_str),
                    Some("direct" | "reject" | "dns")
                ) {
                    continue;
                }
                let mut seen = std::collections::HashSet::new();
                let mut next = Some(name.as_str());
                while let Some(n) = next {
                    if !seen.insert(n) || !profile.proxies.contains_key(n) {
                        break;
                    }
                    next = profile.proxies[n].get("dialer-proxy").and_then(Value::as_str);
                }
                if next.is_none() {
                    profile.nodes.push(name.clone())
                } else {
                    profile.warnings.push("missingDependency".into());
                }
            }
            profile.warnings.sort();
            profile.warnings.dedup();
            profile.revision = Sha256::digest(serde_yaml_ng::to_string(&profile.proxies)?.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
        } else {
            profile.warnings.push("invalidProfile".into());
        }
        result.push(profile);
    }
    ensure!(
        uids.iter().all(|uid| result.iter().any(|p| &p.uid == uid)),
        "Subscription changed"
    );
    Ok(result)
}

fn provider_nodes(provider: &Value, nodes: Vec<Value>) -> Result<Vec<Value>> {
    let patterns = |key: &str| -> Result<Vec<regex::Regex>> {
        provider
            .get(key)
            .and_then(Value::as_str)
            .into_iter()
            .flat_map(|s| s.split('`'))
            .filter(|s| !s.is_empty())
            .map(|s| Ok(regex::Regex::new(s)?))
            .collect()
    };
    let includes = patterns("filter")?;
    let excludes = patterns("exclude-filter")?;
    let excludes_type = provider.get("exclude-type").and_then(Value::as_str).unwrap_or("");
    let overrides = provider.get("override").and_then(Value::as_mapping);
    let mut result = Vec::new();
    for mut node in nodes {
        let Some(name) = node.get("name").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let ty = node.get("type").and_then(Value::as_str).unwrap_or("");
        if !includes.is_empty() && !includes.iter().any(|r| r.is_match(&name))
            || excludes.iter().any(|r| r.is_match(&name))
            || excludes_type.split('|').any(|v| ty.eq_ignore_ascii_case(v))
        {
            continue;
        }
        if let Some(dialer) = provider.get("dialer-proxy") {
            node["dialer-proxy"] = dialer.clone();
        }
        if let Some(opts) = overrides {
            for (key, value) in opts {
                match key.as_str() {
                    Some("additional-prefix" | "additional-suffix") => {}
                    Some(
                        field @ ("tfo" | "mptcp" | "udp" | "udp-over-tcp" | "up" | "down" | "dialer-proxy"
                        | "skip-cert-verify" | "interface-name" | "routing-mark" | "ip-version"),
                    ) => node[field] = value.clone(),
                    _ => anyhow::bail!("Unsupported provider transformation"),
                }
            }
            node["name"] = format!(
                "{}{}{}",
                opts.get("additional-prefix").and_then(Value::as_str).unwrap_or(""),
                name,
                opts.get("additional-suffix").and_then(Value::as_str).unwrap_or("")
            )
            .into();
        }
        result.push(node);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filtered_provider_keeps_dialer_and_effective_name() -> Result<()> {
        let provider: Value =
            serde_yaml_ng::from_str("filter: ^JP\ndialer-proxy: upstream\noverride: {additional-prefix: 'A-'}")?;
        let nodes = serde_yaml_ng::from_str("[{name: JP1, type: ss}, {name: US1, type: ss}]")?;
        let nodes = provider_nodes(&provider, nodes)?;
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0]["name"].as_str(), Some("A-JP1"));
        assert_eq!(nodes[0]["dialer-proxy"].as_str(), Some("upstream"));
        Ok(())
    }
}
