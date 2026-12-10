use super::catalog::{NodeRef, Profile};
use crate::{config::Config, utils::dirs};
use anyhow::{Context as _, Result, ensure};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead as _, BufReader, Write as _},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};
use sysinfo::{Pid, ProcessesToUpdate, System};

fn executable(dir: &Path) -> PathBuf {
    dir.join(format!("verge-node-audit{}", std::env::consts::EXE_SUFFIX))
}

#[cfg(any(test, windows))]
fn windows_image_path(path: &str) -> String {
    let path = path.to_lowercase();
    if let Some(unc) = path.strip_prefix(r"\\?\unc\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
    }
}

fn same_executable(actual: &Path, expected: &Path) -> bool {
    #[cfg(windows)]
    {
        windows_image_path(&actual.to_string_lossy()) == windows_image_path(&expected.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        actual == expected
    }
}
pub struct DelayTest {
    pub port: u16,
    pub secret: String,
    pub url: String,
    pub timeout: u64,
    pub client: reqwest::Client,
}
pub fn recover(dir: &Path) -> Result<()> {
    let record = dir.join("audit-helper.pid");
    let value = match fs::read_to_string(&record) {
        Ok(value) => value,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let pid = Pid::from_u32(value.trim().parse()?);
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    if let Some(process) = system.process(pid) {
        let path = process.exe().context("Cannot verify audit helper identity")?;
        if same_executable(path, &executable(dir)) {
            ensure!(process.kill(), "Cannot stop old audit helper");
            for _ in 0..30 {
                system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
                if system.process(pid).is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            ensure!(system.process(pid).is_none(), "Old audit helper still active");
        }
    }
    fs::remove_file(record)?;
    Ok(())
}

pub struct Helper {
    pub delay: DelayTest,
    pub dns: Option<super::entry::PhysicalDns>,
    child: Child,
    dir: PathBuf,
    pub ports: Vec<u16>,
    pub password: String,
}
impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        if self.child.wait().is_ok() {
            let _ = fs::remove_file(self.dir.join("audit-ready"));
            let _ = fs::remove_file(self.dir.join("audit-helper.pid"));
        }
    }
}

pub async fn launch(profile: &Profile, nodes: &[NodeRef]) -> Result<Helper> {
    let dir = dirs::app_home_dir()?.join("node-audit-bin");
    let core = Config::verge().await.latest_arc().get_valid_clash_core();
    let source = std::env::current_exe()?.with_file_name(format!("{core}{}", std::env::consts::EXE_SUFFIX));
    let verge = Config::verge().await.latest_arc();
    let unified = Config::clash()
        .await
        .latest_arc()
        .0
        .get("unified-delay")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let runtime = Config::runtime().await.latest_arc();
    let effective = runtime.config.as_ref();
    let unified = effective
        .and_then(|c| c.get("unified-delay"))
        .and_then(|v| v.as_bool())
        .unwrap_or(unified);
    let tun = effective
        .and_then(|c| c.get("tun"))
        .and_then(|v| v.get("enable"))
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| verge.enable_tun_mode.unwrap_or(false));
    let mut helper = launch_from(dir, source, profile, nodes, unified, tun).await?;
    if let Some(url) = verge
        .default_latency_test
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        helper.delay.url = url.to_owned();
    }
    if let Some(ms) = verge.default_latency_timeout.filter(|v| *v > 0) {
        helper.delay.timeout = ms as u64;
    }
    Ok(helper)
}

async fn launch_from(
    dir: PathBuf,
    source: PathBuf,
    profile: &Profile,
    nodes: &[NodeRef],
    unified: bool,
    _tun: bool,
) -> Result<Helper> {
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    recover(&dir)?;
    let target = executable(&dir);
    let meta = source.metadata()?;
    if !target
        .metadata()
        .is_ok_and(|m| m.len() == meta.len() && m.modified().ok() == meta.modified().ok())
    {
        if target.exists() {
            fs::remove_file(&target)?;
        }
        if fs::hard_link(&source, &target).is_err() {
            fs::copy(&source, &target)?;
            fs::OpenOptions::new()
                .write(true)
                .open(&target)?
                .set_modified(meta.modified()?)?;
        }
    }
    let mut dependencies = BTreeMap::new();

    let mut listeners = Vec::new();

    let password = format!("{:016x}{:016x}", getrandom::u64()?, getrandom::u64()?);
    for node in nodes {
        let mut name = node.node_name.as_str();
        while !dependencies.contains_key(name) {
            let proxy = profile.proxies.get(name).context("Missing dialer dependency")?;
            dependencies.insert(name.to_owned(), proxy);
            let Some(next) = proxy.get("dialer-proxy").and_then(|v| v.as_str()) else {
                break;
            };
            name = next;
        }
        listeners.push(json!({"name":format!("audit-{}",listeners.len()),"listen":"127.0.0.1","type":"mixed","udp":false,"users":[{"username":"audit","password":password}],"proxy":node.node_name,"port":0}));
    }
    let delay = DelayTest {
        port: 0,
        secret: format!("{:016x}{:016x}", getrandom::u64()?, getrandom::u64()?),
        url: "http://cp.cloudflare.com/generate_204".into(),
        timeout: 10000,
        client: reqwest::Client::builder().no_proxy().build()?,
    };
    let mut config = json!({"external-controller":"127.0.0.1:0","secret":delay.secret,"unified-delay":unified,"proxies":dependencies.values().collect::<Vec<_>>(),"listeners":listeners,"rules":["MATCH,REJECT"],"dns":{"enable":false},"tun":{"enable":false},"log-level":"info","mode":"rule","ipv6":true});
    #[cfg(target_os = "macos")]
    let dns = {
        let routes = Command::new("/usr/sbin/netstat").args(["-rn", "-f", "inet"]).output()?;
        let routes = String::from_utf8(routes.stdout)?;
        let interface = routes
            .lines()
            .filter_map(|line| {
                let fields: Vec<_> = line.split_whitespace().collect();
                (fields.first() == Some(&"default"))
                    .then(|| fields.get(3).copied())
                    .flatten()
            })
            .find(|iface| iface.starts_with("en") && iface[2..].parse::<u32>().is_ok())
            .context("No physical default interface")?;
        config["interface-name"] = json!(interface);
        // System DNS can hand the helper a main-core fake IP even when the dialer is interface-bound.
        let option = Command::new("/usr/sbin/ipconfig")
            .args(["getoption", interface, "domain_name_server"])
            .output()?;
        let mut resolvers = String::from_utf8(option.stdout)?
            .split_whitespace()
            .filter_map(|v| v.parse::<std::net::IpAddr>().ok())
            .collect::<Vec<_>>();
        if resolvers.is_empty() {
            resolvers = crate::utils::resolve::dns::system_dns_upstreams()
                .await?
                .default
                .iter()
                .filter_map(|v| v.parse().ok())
                .collect();
        }
        ensure!(!resolvers.is_empty(), "No physical interface DNS available");
        let servers = resolvers
            .iter()
            .map(|ip| format!("udp://{}#{interface}", std::net::SocketAddr::new(*ip, 53)))
            .collect::<Vec<_>>();
        config["dns"] = json!({"enable":true,"ipv6":true,"enhanced-mode":"redir-host","nameserver":servers,"proxy-server-nameserver":servers});
        use network_interface::{NetworkInterface, NetworkInterfaceConfig as _};
        let index = NetworkInterface::show()?
            .into_iter()
            .find(|i| i.name == interface)
            .context("Missing physical interface index")?
            .index;
        Some(super::entry::PhysicalDns {
            servers: resolvers,
            index,
        })
    };
    #[cfg(not(target_os = "macos"))]
    let dns = super::entry::PhysicalDns::discover();
    #[cfg(windows)]
    if let Some(physical) = &dns {
        let iface = &physical.name;
        let servers = physical
            .servers
            .iter()
            .map(|ip| format!("udp://{}#{iface}", std::net::SocketAddr::new(*ip, 53)))
            .collect::<Vec<_>>();
        config["interface-name"] = json!(iface);
        config["dns"] = json!({"enable":true,"ipv6":true,"enhanced-mode":"redir-host","nameserver":servers,"proxy-server-nameserver":servers});
    } else if _tun {
        anyhow::bail!("无法确定物理网卡或 DNS，已停止节点体检");
    }
    let yaml = serde_json::to_vec(&config)?;
    let ready_file = dir.join("audit-ready");
    if ready_file.try_exists()? {
        fs::remove_file(&ready_file)?;
    }
    let mut command = Command::new(&target);
    // Listener sockets bind before OnRunning. The fixed post-up hook runs after configuration activation.
    command.current_dir(&dir).args(["-post-up", "echo ready > audit-ready"]);
    command
        .arg("-d")
        .arg(&dir)
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("CLASH_") {
            command.env_remove(key);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }

    let mut helper = Helper {
        delay,
        dns,
        child: command.spawn()?,
        dir,
        ports: vec![0; nodes.len()],
        password,
    };
    fs::write(helper.dir.join("audit-helper.pid"), helper.child.id().to_string())?;
    helper
        .child
        .stdin
        .take()
        .context("Missing helper stdin")?
        .write_all(&yaml)?;
    let stdout = helper.child.stdout.take().context("Missing helper output")?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(std::result::Result::ok) {
            if let Some(port) = controller_port(&line) {
                let _ = tx.send((None, port));
            }
            if let Some((slot, port)) = listener_address(&line) {
                let _ = tx.send((Some(slot), port));
            }
        }
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while helper.delay.port == 0 || helper.ports.contains(&0) {
            let (slot, port) = rx.recv().await.context("Audit helper exited before startup")?;
            if let Some(slot) = slot {
                *helper.ports.get_mut(slot).context("Unknown audit listener")? = port;
            } else {
                helper.delay.port = port;
            }
        }
        while !ready_file.try_exists()? {
            ensure!(
                helper.child.try_wait()?.is_none(),
                "Audit helper exited before activation"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("Audit listener startup timed out")??;
    Ok(helper)
}

fn controller_port(line: &str) -> Option<u16> {
    line.split_once("RESTful API listening at: 127.0.0.1:")?
        .1
        .trim_end_matches('"')
        .parse()
        .ok()
}

fn listener_address(line: &str) -> Option<(usize, u16)> {
    let (_, rest) = line
        .split_once("Mixed(http+socks)[audit-")
        .or_else(|| line.split_once("Mixed[audit-"))?;
    let (slot, rest) = rest.split_once("] proxy listening at: 127.0.0.1:")?;
    let port = rest.trim_end_matches('"').parse().ok()?;
    (port != 0).then_some((slot.parse().ok()?, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_only_private_windows_image_and_local_controller() {
        assert_eq!(
            windows_image_path(r"\\?\C:\Audit\VERGE-NODE-AUDIT.EXE"),
            windows_image_path(r"c:\audit\verge-node-audit.exe")
        );
        assert_ne!(
            windows_image_path(r"c:\audit\verge-node-audit.exe"),
            windows_image_path(r"c:\core\verge-mihomo.exe")
        );
        assert_eq!(
            controller_port("RESTful API listening at: 127.0.0.1:54321"),
            Some(54321)
        );
        assert_eq!(controller_port("RESTful API listening at: 0.0.0.0:54321"), None);
    }
    #[tokio::test]
    async fn packaged_helper_starts_from_stdin_and_releases_port() -> Result<()> {
        let source = std::env::current_exe()?
            .parent()
            .and_then(Path::parent)
            .context("Missing target dir")?
            .join(format!("verge-mihomo{}", std::env::consts::EXE_SUFFIX));
        let dir = std::env::temp_dir().join(format!("verge-audit-test-{}", getrandom::u64()?));
        let marker = format!("audit-test-{}", getrandom::u64()?);
        let proxy = serde_yaml_ng::to_value(
            json!({"type":"http","name":"Test","server":"127.0.0.1","port":1,"username":"audit","password":marker}),
        )?;
        let profile = Profile {
            uid: "test".into(),
            name: "Test".into(),
            revision: "r".into(),
            nodes: vec!["Test".into()],
            warnings: vec![],
            proxies: BTreeMap::from([("Test".into(), proxy)]),
        };
        let node = NodeRef {
            profile_uid: "test".into(),
            snapshot_revision: "r".into(),
            node_name: "Test".into(),
        };
        let helper = launch_from(dir.clone(), source, &profile, &[node], false, false).await?;
        let port = helper.ports[0];
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
        assert!(dir.join("audit-helper.pid").exists());
        drop(helper);
        assert!(!dir.join("audit-helper.pid").exists());
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if path != executable(&dir) {
                assert!(
                    !fs::read(path)?
                        .windows(marker.len())
                        .any(|bytes| bytes == marker.as_bytes())
                );
            }
        }
        fs::remove_dir_all(dir)?;
        Ok(())
    }
    #[test]
    fn recover_terminates_only_the_recorded_helper() -> Result<()> {
        let source = std::env::current_exe()?
            .parent()
            .and_then(Path::parent)
            .context("Missing target dir")?
            .join(format!("verge-mihomo{}", std::env::consts::EXE_SUFFIX));
        let dir = std::env::temp_dir().join(format!("verge-audit-recovery-{}", getrandom::u64()?));
        fs::create_dir(&dir)?;
        let target = executable(&dir);
        fs::copy(source, &target)?;
        let mut child = Command::new(&target)
            .arg("-d")
            .arg(&dir)
            .args(["-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take();
        fs::write(dir.join("audit-helper.pid"), child.id().to_string())?;
        let reaper = std::thread::spawn(move || child.wait());
        let outcome = recover(&dir);
        drop(input);
        let status = reaper.join().map_err(|_| anyhow::anyhow!("Reaper thread panicked"))??;
        outcome?;
        ensure!(
            !status.success() && !dir.join("audit-helper.pid").exists(),
            "Recovery did not reap helper"
        );
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires two authorized proxy definitions on stdin with different public exits"]
    async fn two_public_exits() -> Result<()> {
        let proxies: Vec<serde_yaml_ng::Value> =
            serde_yaml_ng::from_reader(std::io::stdin()).map_err(|_| anyhow::anyhow!("Invalid proxy fixture"))?;
        ensure!(proxies.len() == 2, "Expected two proxy definitions");
        let mut profile = Profile {
            uid: "fixture".into(),
            name: "fixture".into(),
            revision: "test".into(),
            nodes: vec![],
            warnings: vec![],
            proxies: BTreeMap::new(),
        };
        let mut nodes = Vec::new();
        for (i, mut proxy) in proxies.into_iter().enumerate() {
            let name = format!("exit-{i}");
            proxy["name"] = name.clone().into();
            profile.proxies.insert(name.clone(), proxy);
            nodes.push(NodeRef {
                profile_uid: "fixture".into(),
                snapshot_revision: "test".into(),
                node_name: name,
            });
        }
        let source = std::env::current_exe()?
            .parent()
            .and_then(Path::parent)
            .context("Missing target dir")?
            .join(format!("verge-mihomo{}", std::env::consts::EXE_SUFFIX));
        let dir = std::env::temp_dir().join(format!("verge-audit-live-{}", getrandom::u64()?));
        let helper = launch_from(dir.clone(), source, &profile, &nodes, false, false).await?;
        let cache = tokio::sync::Mutex::new(super::super::probe::IpCache::default());
        let probe = |i: usize| {
            super::super::probe::run(
                helper.ports[i],
                &helper.password,
                &cache,
                &helper.delay,
                &nodes[i].node_name,
                None,
            )
        };
        let (first, second) = tokio::join!(probe(0), probe(1));
        drop(helper);
        fs::remove_dir_all(dir)?;
        let reports = [first?, second?];
        for report in &reports {
            println!(
                "CF={} ordinary={} URLTest ms={} GPT={} GitHub={} CF source={} ipinfo HTTP={}",
                report["cf"],
                report["ordinary"],
                report["ms"],
                report["gpt_status"],
                report["github"],
                report["cf_source"],
                report["info_status"]
            );
            ensure!(
                report["cf"].is_string() && report["ordinary"].is_string(),
                "Public trace unavailable"
            );
            ensure!(
                report["score_min"].as_u64() <= report["score_max"].as_u64()
                    && report["score_max"].as_u64().is_some_and(|v| v <= 100),
                "Invalid score"
            );
            println!(
                "CF={} ipinfo={} score={}-{}",
                report["cf"], report["ordinary"], report["score_min"], report["score_max"]
            );
        }
        ensure!(
            reports[0]["cf_ip"] != reports[1]["cf_ip"],
            "Expected distinct public exits"
        );
        Ok(())
    }
}
