use crate::utils::dirs;
use anyhow::{Result, ensure};
use dns_parser::{Builder, Packet, QueryClass, QueryType, RData, ResponseCode};
use maxminddb::{Reader, geoip2};
use std::{
    collections::BTreeSet,
    io::Write as _,
    net::{IpAddr, SocketAddr},
    time::Duration,
};

type Database = Reader<Vec<u8>>;
const COUNTRY: &str = "Country.mmdb";
// Same release asset as scripts/prebuild.mjs.
const SOURCE: &str = "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/country.mmdb";

pub async fn database() -> Result<Database> {
    load_database(&dirs::app_home_dir()?, &dirs::app_resources_dir()?).await
}

async fn load_database(home: &std::path::Path, resources: &std::path::Path) -> Result<Database> {
    let path = home.join(COUNTRY);
    if path.try_exists()? {
        return Ok(Reader::open_readfile(path)?);
    }
    let resource = resources.join(COUNTRY);
    let bytes = if resource.try_exists()? {
        tokio::fs::read(resource).await?
    } else {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()?
            .get(SOURCE)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?
            .to_vec()
    };
    let mut temp = tempfile::NamedTempFile::new_in(home)?;
    temp.write_all(&bytes)?;
    let db = Reader::from_source(bytes)?;
    ensure!(
        db.metadata.database_type.contains("Country"),
        "Invalid country database"
    );
    match temp.persist_noclobber(&path) {
        Ok(_) => Ok(db),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(Reader::open_readfile(path)?),
        Err(e) => Err(e.error.into()),
    }
}

fn countries(db: &Database, addresses: impl IntoIterator<Item = IpAddr>) -> BTreeSet<String> {
    addresses
        .into_iter()
        .filter_map(|ip| {
            let record = db.lookup::<geoip2::Country>(ip).ok()?;
            let code = record
                .country
                .as_ref()
                .and_then(|c| c.iso_code)
                .or_else(|| record.registered_country.as_ref().and_then(|c| c.iso_code))?;
            if code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()) {
                return Some(code.to_owned());
            }
            match code {
                "GOOGLE" => Some("GCP".into()),
                "CLOUDFLARE" => Some("CF".into()),
                _ => None,
            }
        })
        .collect()
}

pub struct PhysicalDns {
    pub servers: Vec<IpAddr>,
    pub index: u32,
    #[cfg(windows)]
    pub name: String,
}

#[cfg(windows)]
fn physical_route_metrics() -> Option<std::collections::HashMap<u32, u32>> {
    use windows_sys::Win32::{NetworkManagement::IpHelper::*, Networking::WinSock::AF_UNSPEC};
    let mut table = std::ptr::null_mut();
    // GetIpForwardTable2 owns the variable-length table until FreeMibTable.
    unsafe {
        if GetIpForwardTable2(AF_UNSPEC, &mut table) != 0 {
            return None;
        }
        let mut metrics = std::collections::HashMap::<u32, u32>::new();
        let routes = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        for r in routes
            .iter()
            .filter(|r| r.DestinationPrefix.PrefixLength == 0 && !r.Loopback && r.ValidLifetime > 0)
        {
            let mut iface = MIB_IPINTERFACE_ROW::default();
            InitializeIpInterfaceEntry(&mut iface);
            iface.InterfaceIndex = r.InterfaceIndex;
            iface.Family = r.DestinationPrefix.Prefix.si_family;
            if GetIpInterfaceEntry(&mut iface) == 0 && iface.Connected {
                let metric = r.Metric.saturating_add(iface.Metric);
                metrics
                    .entry(r.InterfaceIndex)
                    .and_modify(|m| *m = (*m).min(metric))
                    .or_insert(metric);
            }
        }
        FreeMibTable(table.cast());
        Some(metrics)
    }
}
#[cfg(not(target_os = "macos"))]
impl PhysicalDns {
    pub fn discover() -> Option<Self> {
        #[cfg(windows)]
        let metrics = physical_route_metrics()?;
        let interfaces = netdev::get_interfaces().into_iter().filter(|i| {
            i.is_up() && i.is_physical() && i.dns_servers.iter().any(|ip| !ip.is_loopback() && !ip.is_unspecified())
        });
        #[cfg(windows)]
        let iface = interfaces
            .filter(|i| metrics.contains_key(&i.index))
            .min_by_key(|i| metrics[&i.index])?;
        #[cfg(not(windows))]
        let iface = interfaces.max_by_key(|i| (i.default, i.gateway.is_some()))?;
        Some(Self {
            index: iface.index,
            #[cfg(windows)]
            name: iface.friendly_name.filter(|s| !s.is_empty())?,
            servers: iface
                .dns_servers
                .into_iter()
                .filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
                .collect(),
        })
    }
}

impl PhysicalDns {
    async fn query(&self, server: IpAddr, host: &str, ty: QueryType) -> Option<Vec<IpAddr>> {
        let id = getrandom::u32().ok()? as u16;
        let mut query = Builder::new_query(id, true);
        query.add_question(host, false, ty, QueryClass::IN);
        let request = query.build().ok()?;
        let remote = match server {
            IpAddr::V6(ip) if ip.is_unicast_link_local() => std::net::SocketAddrV6::new(ip, 53, 0, self.index).into(),
            _ => SocketAddr::new(server, 53),
        };
        let socket = socket2::Socket::new(socket2::Domain::for_address(remote), socket2::Type::DGRAM, None).ok()?;
        #[cfg(unix)]
        {
            let index = std::num::NonZeroU32::new(self.index)?;
            if remote.is_ipv4() {
                socket.bind_device_by_index_v4(Some(index))
            } else {
                socket.bind_device_by_index_v6(Some(index))
            }
            .ok()?;
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawSocket;
            use windows_sys::Win32::Networking::WinSock::{
                IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, setsockopt,
            };
            let (level, option, index) = if server.is_ipv4() {
                (IPPROTO_IP, IP_UNICAST_IF, self.index.to_be())
            } else {
                (IPPROTO_IPV6, IPV6_UNICAST_IF, self.index)
            };
            // Winsock expects the IPv4 interface index in network byte order.
            if unsafe { setsockopt(socket.as_raw_socket() as _, level, option, (&raw const index).cast(), 4) } != 0 {
                return None;
            }
        }
        socket.set_nonblocking(true).ok()?;
        let udp = tokio::net::UdpSocket::from_std(socket.into()).ok()?;
        udp.connect(remote).await.ok()?;
        udp.send(&request).await.ok()?;
        let mut buf = [0; 4096];
        let len = tokio::time::timeout(Duration::from_secs(3), udp.recv(&mut buf))
            .await
            .ok()?
            .ok()?;
        let packet = Packet::parse(&buf[..len]).ok()?;
        if packet.header.id != id
            || packet.header.query
            || packet.header.truncated
            || packet.header.response_code != ResponseCode::NoError
        {
            return None;
        }
        Some(
            packet
                .answers
                .into_iter()
                .filter_map(|answer| match answer.data {
                    RData::A(v) => Some(IpAddr::V4(v.0)),
                    RData::AAAA(v) => Some(IpAddr::V6(v.0)),
                    _ => None,
                })
                .collect(),
        )
    }
}

pub async fn locate(db: Option<&Database>, dns: Option<&PhysicalDns>, server: Option<&str>) -> BTreeSet<String> {
    let (Some(db), Some(host)) = (db, server) else {
        return BTreeSet::new();
    };
    if let Ok(ip) = host.parse() {
        return countries(db, [ip]);
    }
    let host = host.trim_end_matches('.');
    if host.len() > 253 || host.split('.').any(|s| s.is_empty() || s.len() >= 63) {
        return BTreeSet::new();
    }
    if let Some(dns) = dns {
        for _ in 0..2 {
            for &server in &dns.servers {
                let (v4, v6) = tokio::join!(
                    dns.query(server, host, QueryType::A),
                    dns.query(server, host, QueryType::AAAA)
                );
                if v4.is_some() || v6.is_some() {
                    return countries(db, v4.into_iter().flatten().chain(v6.into_iter().flatten()));
                }
            }
        }
    }
    BTreeSet::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn missing_database_is_restored_once_from_resource() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let resources = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
        load_database(temp.path(), &resources).await?;
        let cached = load_database(temp.path(), &temp.path().join("missing")).await?;
        assert_eq!(
            countries(&cached, ["223.5.5.5".parse()?]),
            BTreeSet::from(["CN".into()])
        );
        Ok(())
    }
    #[tokio::test]
    #[ignore = "requires access to the GeoIP release source"]
    async fn download_missing_database() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let db = load_database(temp.path(), &temp.path().join("missing")).await?;
        assert_eq!(countries(&db, ["223.5.5.5".parse()?]), BTreeSet::from(["CN".into()]));
        Ok(())
    }
    #[test]
    fn bundled_country_database_resolves_domestic_and_overseas() -> Result<()> {
        let db = Reader::open_readfile(concat!(env!("CARGO_MANIFEST_DIR"), "/resources/Country.mmdb"))?;
        for (ip, expected) in [("223.5.5.5", "CN"), ("81.2.69.142", "GB")] {
            assert_eq!(countries(&db, [ip.parse()?]), BTreeSet::from([expected.to_owned()]));
        }
        Ok(())
    }
}
