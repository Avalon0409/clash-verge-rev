use anyhow::Result;
use reqwest::{Client, Proxy};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    error::Error as _,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

pub fn client(port: u16, password: Option<&str>) -> Result<Client> {
    Ok(proxy_builder(port, password, "http")?.cookie_store(true).build()?)
}

fn proxy_builder(port: u16, password: Option<&str>, scheme: &str) -> Result<reqwest::ClientBuilder> {
    let mut proxy = Proxy::all(format!("{scheme}://127.0.0.1:{port}"))?;
    if let Some(password) = password {
        proxy = proxy.basic_auth("audit", password);
    }
    Ok(Client::builder()
        .no_proxy()
        .proxy(proxy)
        .http1_only()
        .timeout(Duration::from_secs(12))
        .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"))
}

#[derive(Default)]
pub struct IpCache {
    entries: HashMap<IpAddr, Value>,
    next: Option<Instant>,
}

impl IpCache {
    async fn lookup(&mut self, client: &Client, ip: IpAddr) -> Option<Value> {
        if let Some(v) = self.entries.get(&ip) {
            return Some(v.clone());
        }
        let v = self.request(client, Some(ip)).await?;
        self.entries.insert(ip, v.clone());
        Some(v)
    }
    async fn request(&mut self, client: &Client, target: Option<IpAddr>) -> Option<Value> {
        if let Some(next) = self.next {
            if next.saturating_duration_since(Instant::now()) > Duration::from_secs(2) {
                return None;
            }
            tokio::time::sleep_until(next.into()).await;
        }
        self.next = Some(Instant::now() + Duration::from_millis(250));
        if let Some(ip) = target {
            self.entries.insert(ip, Value::Null);
        }
        let url = match target {
            Some(ip) => format!(
                "http://ip-api.com/json/{ip}?fields=status,countryCode,regionName,city,isp,org,as,hosting,proxy,mobile,query"
            ),
            None => "http://ip-api.com/json/?fields=status,countryCode,query".into(),
        };
        let resp = client.get(url).send().await.ok()?;
        let headers = resp.headers();
        if resp.status().as_u16() == 429 || headers.get("x-rl").and_then(|v| v.to_str().ok()) == Some("0") {
            let seconds = headers
                .get("x-ttl")
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                .unwrap_or(60);
            self.next = Some(Instant::now() + Duration::from_secs(seconds.min(86400)));
        }
        let v: Value = resp.error_for_status().ok()?.json().await.ok()?;
        if v["status"] != "success"
            || target.is_some_and(|ip| v["query"].as_str().and_then(|s| s.parse::<IpAddr>().ok()) != Some(ip))
        {
            return None;
        }
        Some(v)
    }
}

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|l| l.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
}
pub(super) fn masked(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            format!("{a}.{b}.{c}.x")
        }
        IpAddr::V6(ip) => format!(
            "{:x}:{:x}:{:x}::/48",
            ip.segments()[0],
            ip.segments()[1],
            ip.segments()[2]
        ),
    }
}
async fn trace(client: &Client, url: &str) -> Option<(IpAddr, String, String)> {
    let body = client
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    let region = field(&body, "loc")?;
    if region.len() != 2 {
        return None;
    }
    Some((
        field(&body, "ip")?.parse().ok()?,
        region.into(),
        field(&body, "colo").unwrap_or("").into(),
    ))
}
async fn api(client: &Client, url: &str) -> (Option<bool>, Option<u16>) {
    let mut req = client.get(url);
    if url.contains("anthropic.com") {
        req = req.header("anthropic-version", "2023-06-01");
    }
    let Ok(resp) = req.send().await else {
        return (None, None);
    };
    let status = resp.status().as_u16();
    let body = resp.json::<Value>().await.unwrap_or(Value::Null);
    let error = &body["error"];
    let msg = error["message"].as_str().unwrap_or("").to_ascii_lowercase();
    let value = if (status == 401 || status == 400) && error.is_object() {
        Some(true)
    } else if status == 403
        && (msg.contains("country")
            || msg.contains("region")
            || error["code"] == "unsupported_country_region_territory")
    {
        Some(false)
    } else {
        None
    };
    (value, Some(status))
}

#[derive(Serialize)]
pub struct Points {
    key: &'static str,
    earned: u8,
    possible: u8,
    unknown: u8,
    reason: &'static str,
    evidence: String,
}
fn points(key: &'static str, parts: &[(Option<u8>, u8)]) -> Points {
    Points {
        key,
        reason: "unknown",
        evidence: String::new(),
        earned: parts.iter().filter_map(|p| p.0).sum(),
        possible: parts.iter().map(|p| p.1).sum(),
        unknown: parts.iter().filter(|p| p.0.is_none()).map(|p| p.1).sum(),
    }
}
fn classify_ip_class(geo: &Value, fallback_org: Option<&str>) -> (&'static str, u8) {
    if geo["proxy"].as_bool() == Some(true) {
        return ("proxy", 6);
    }
    let meta = format!(
        "{} {} {}",
        geo["isp"].as_str().unwrap_or(""),
        geo["org"].as_str().unwrap_or(""),
        geo["as"].as_str().or(fallback_org).unwrap_or("")
    )
    .to_ascii_lowercase();
    let known_residential = [
        "chunghwa",
        "hinet",
        "hong kong broadband",
        "hkbn",
        "pccw",
        "hkt limited",
        "comcast",
        "xfinity",
        "verizon",
        "at&t",
        "spectrum",
        "charter communications",
        "singtel",
        "starhub",
        "m1 limited",
        "ntt communications",
        "softbank bb",
        "kddi",
        "kbro",
        "taiwan broadband",
        "t-mobile",
        "vodafone",
        "deutsche telekom",
        "orange",
        "telstra",
        "rogers",
        "bell canada",
    ]
    .iter()
    .any(|kw| meta.contains(kw));
    if known_residential {
        return ("isp", 30);
    }
    if geo["hosting"].as_bool() == Some(true) {
        return ("hosting", 18);
    }
    let known_dc = [
        "amazon",
        "aws",
        "google",
        "microsoft",
        "azure",
        "digitalocean",
        "linode",
        "akamai",
        "vultr",
        "leaseweb",
        "hetzner",
        "ovh",
        "oracle",
        "cloudflare",
        "g-core",
        "fdcservers",
        "cogent",
        "datacamp",
        "choopa",
        "zenlayer",
        "nearoute",
        "moedove",
        "komi",
        "dmit",
        "bandwagon",
        "it7",
        "psychz",
        "quadranet",
        "xtom",
        "misaka",
        "sakura",
        "contabo",
        "kamatera",
        "lightnode",
        "baxet",
        "host",
        "cloud",
        "server",
        "datacenter",
        "data center",
        "vps",
        "idc",
    ]
    .iter()
    .any(|kw| meta.contains(kw));
    if known_dc {
        return ("hosting", 18);
    }
    if geo["hosting"].as_bool() == Some(false) {
        return ("isp", 28);
    }
    ("unknown", 18)
}
// Country-level service lists; regional exceptions still rely on the API response.
const OPENAI: &str = "AD AE AF AG AL AM AO AR AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BR BS BT BW BZ CA CD CF CG CH CI CL CM CO CR CV CY CZ DE DJ DK DM DO DZ EC EE EG ER ES ET FI FJ FM FO FR GA GB GD GE GF GH GL GM GN GP GQ GR GT GW GY HN HR HT HU ID IE IL IN IQ IS IT JM JO JP KE KG KH KI KM KN KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MQ MR MT MU MV MW MX MY MZ NA NC NE NG NI NL NO NP NR NZ OM PA PE PF PG PH PK PL PM PS PT PW PY QA RE RO RS RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SZ TD TF TG TH TJ TL TM TN TO TR TT TV TW TZ UA UG US UY UZ VA VC VN VU WF WS YE YT ZA ZM ZW";
const ANTHROPIC: &str = "AD AE AG AL AM AO AR AT AU AZ BA BB BD BE BF BG BH BI BJ BN BO BR BS BT BW BZ CA CD CF CG CH CI CL CM CO CR CV CY CZ DE DJ DK DM DO DZ EC EE EG ER ES ET FI FJ FM FR GA GB GD GE GH GM GN GQ GR GT GW GY HN HR HT HU ID IE IL IN IQ IS IT JM JO JP KE KG KH KI KM KN KR KW KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MG MH MK ML MN MR MT MU MV MW MX MY MZ NA NE NG NI NL NO NP NR NZ OM PA PE PG PH PK PL PS PT PW PY QA RO RS RW SA SB SC SD SE SG SI SK SL SM SN SO SR SS ST SV SZ TD TG TH TJ TL TM TN TO TR TT TV TW TZ UA UG US UY UZ VA VC VN VU WS ZA ZM ZW";
fn ai(regions: &str, region: Option<&str>, auth: Option<bool>) -> u8 {
    if auth == Some(false) || region.is_some_and(|c| !regions.split_ascii_whitespace().any(|r| r == c)) {
        0
    } else if auth == Some(true) {
        10
    } else if region.is_some() {
        5
    } else {
        0
    }
}
fn reset(error: &reqwest::Error) -> bool {
    let mut cause = error.source();
    while let Some(e) = cause {
        if e.downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset)
        {
            return true;
        }
        cause = e.source();
    }
    false
}

const fn latency_points(ms: Option<u64>) -> u8 {
    match ms {
        None => 0,
        Some(0..150) => 15,
        Some(150..300) => 12,
        Some(300..500) => 8,
        Some(500..800) => 4,
        Some(_) => 1,
    }
}

async fn native_delay(delay: &super::helper::DelayTest, node_name: &str) -> Result<Option<u64>> {
    let mut url = reqwest::Url::parse(&format!("http://127.0.0.1:{}/", delay.port))?;
    url.path_segments_mut()
        .map_err(|()| anyhow::anyhow!("Invalid audit controller URL"))?
        .pop_if_empty()
        .extend(["proxies", node_name, "delay"]);
    let ms = match delay
        .client
        .get(url)
        .bearer_auth(&delay.secret)
        .query(&[("url", delay.url.clone()), ("timeout", delay.timeout.to_string())])
        .timeout(Duration::from_millis(delay.timeout + 1000))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.ok().and_then(|v| v["delay"].as_u64()),
        _ => None,
    };
    Ok(ms)
}
fn unreachable_report() -> Value {
    let mut scores = [
        points("base", &[(Some(0), 25)]),
        points("attributes", &[(Some(0), 30)]),
        points("ai", &[(Some(0), 30)]),
        points("link", &[(Some(0), 15)]),
    ];
    for s in &mut scores {
        s.reason = "unreachable";
        s.evidence = "外网连通检测失败 (generate_204)".into();
    }
    json!({
        "unreachable": true, "score_min": 0, "score_max": 0, "scores": scores,
        "ms": null, "ip": null,
        "country": null, "asn": null, "isp": null, "city": null,
        "hosting": null, "proxy": null, "ip_class": "unknown",
        "ordinary": null,"ordinary_ip":null, "info_status": null, "cf_source": "1.1.1.1", "cf": null, "cf_ip": null, "colo": null,
        "gpt": null, "claude": null, "gpt_ip": null, "claude_ip": null,
        "gpt_status": null, "claude_status": null,
        "gpt_ok": false, "claude_ok": false, "gemini_ok": null,
        "gemini_region": null, "gemini_web_reason": "外网不通",
        "google_ipv4_state":"unknown","google_domain_state":null,"google_reason":"外网不通", "google_status": null,
        "google_api": null, "gemini_api_domain_state": null, "gemini_api_state": null, "challenge": null, "restricted": false,
        "drift": false, "consistent": 0, "ping_reset": false, "ping_status": null,
        "netflix": {
            "licensed": { "title_id": "81280792", "http_status": null, "catalog_page": false, "region": null },
            "original": { "title_id": "80018499", "http_status": null, "catalog_page": false, "region": null }
        },
        "nf": 0, "media": [], "github": null,
        "checked_at": chrono::Utc::now().timestamp_millis(), "score_version": 11
    })
}
fn consistency(countries: [Option<&str>; 4]) -> (bool, u8) {
    let observed_countries: Vec<&str> = countries.iter().flatten().copied().collect();
    let drift = observed_countries
        .iter()
        .any(|c| observed_countries.iter().any(|other| other != c));
    let consistent: u8 = if drift {
        2
    } else if countries[0].is_some() && observed_countries.len() >= 2 {
        6
    } else if !observed_countries.is_empty() {
        4
    } else {
        0
    };
    (drift, consistent)
}
const GOOGLE_HOME: &str = "https://www.google.com/";

fn ipv4_client(port: u16, password: &str, host: &str, ip: Ipv4Addr) -> Result<Client> {
    Ok(proxy_builder(port, Some(password), "socks5")?
        .resolve(host, SocketAddr::new(ip.into(), 443))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

async fn resolve_a(client: &Client, host: &str) -> Option<Ipv4Addr> {
    let dns = client
        .get("https://dns.google/resolve")
        .query(&[("name", host), ("type", "A")])
        .header(reqwest::header::ACCEPT, "application/dns-json")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<Value>()
        .await
        .ok()?;
    if dns["Status"] != 0 {
        return None;
    }
    dns["Answer"]
        .as_array()?
        .iter()
        .filter(|rr| rr["type"] == 1)
        .find_map(|rr| rr["data"].as_str()?.parse().ok())
}

fn google_redirect(status: u16, location: Option<&reqwest::Url>) -> &'static str {
    if status == 429 || location.is_some_and(|url| url.as_str().contains("/sorry")) {
        "challenge"
    } else if status == 302
        && location.is_some_and(|url| url.query_pairs().any(|(k, v)| k == "pref" && v == "hkredirect"))
    {
        "hkredirect"
    } else if status == 200 {
        "ok"
    } else {
        "unknown"
    }
}

async fn google_home(client: &Client) -> (&'static str, Option<u16>, String) {
    let response = match client.get(GOOGLE_HOME).send().await {
        Ok(response) => response,
        Err(err) => {
            return (
                "error",
                None,
                if err.is_timeout() {
                    "请求超时"
                } else {
                    "请求失败"
                }
                .into(),
            );
        }
    };
    let status = response.status().as_u16();
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| response.url().join(v).ok());
    let state = google_redirect(status, location.as_ref());
    let reason = match state {
        "ok" => "IPv4 未触发大陆重定向".into(),
        "hkredirect" => "IPv4 触发大陆重定向".into(),
        "challenge" => "IPv4 请求触发人机验证".into(),
        _ => format!("HTTP {status}，未识别的首页响应"),
    };
    (state, Some(status), reason)
}

async fn probe_google(
    domain: &Client,
    port: u16,
    password: &str,
) -> Result<(&'static str, Option<u16>, String, Option<&'static str>)> {
    let host = "www.google.com";
    let Some(ip) = resolve_a(domain, host).await else {
        return Ok(("unknown", None, "未解析到 Google 首页 A 记录".into(), None));
    };
    let (state, status, reason) = google_home(&ipv4_client(port, password, host, ip)?).await;
    let comparison = if state == "hkredirect" {
        Some(google_home(domain).await.0)
    } else {
        None
    };
    Ok((state, status, reason, comparison))
}

const GEMINI_COUNT_TOKENS_URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.5-flash-lite:countTokens";

async fn check_gemini_api(client: &Client, key: &str) -> (Option<u16>, &'static str) {
    let Ok(resp) = client
        .post(GEMINI_COUNT_TOKENS_URL)
        .header("x-goog-api-key", key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(r#"{"contents":[{"parts":[{"text":"a"}]}]}"#)
        .send()
        .await
    else {
        return (None, "error");
    };
    let status = resp.status().as_u16();
    let body = resp.json::<Value>().await.unwrap_or(Value::Null);
    (Some(status), gemini_api_state(status, &body))
}

fn gemini_api_state(status: u16, body: &Value) -> &'static str {
    if status == 429 {
        return "rate_limited";
    }
    if status == 200 && body["totalTokens"].is_number() {
        return "ok";
    }
    let msg = body["error"]["message"].as_str().unwrap_or("").to_ascii_lowercase();
    let invalid_key = body["error"]["details"]
        .as_array()
        .is_some_and(|details| details.iter().any(|d| d["reason"] == "API_KEY_INVALID"));
    if msg.contains("user location is not supported for the api use") {
        "region_denied"
    } else if msg.contains("api key not valid") || msg.contains("api key expired") || invalid_key || status == 401 {
        "invalid_key"
    } else {
        "error"
    }
}

async fn probe_gemini(
    domain: &Client,
    port: u16,
    password: &str,
    key: Option<&str>,
) -> Result<(Option<u16>, Option<&'static str>, Option<&'static str>)> {
    let Some(key) = key else {
        return Ok((None, None, None));
    };
    let host = "generativelanguage.googleapis.com";
    let Some(ip) = resolve_a(domain, host).await else {
        return Ok((None, Some("error"), None));
    };
    let (status, state) = check_gemini_api(&ipv4_client(port, password, host, ip)?, key).await;
    let comparison = if state == "region_denied" {
        Some(check_gemini_api(domain, key).await.1)
    } else {
        None
    };
    Ok((status, Some(state), comparison))
}

pub async fn run(
    port: u16,
    password: &str,
    cache: &Mutex<IpCache>,
    delay: &super::helper::DelayTest,
    node_name: &str,
    gemini_key: Option<&str>,
) -> Result<Value> {
    let client = client(port, Some(password))?;
    let ms = native_delay(delay, node_name).await?;
    let net_ok = ms.is_some()
        || client
            .get("https://www.gstatic.com/generate_204")
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success());
    if !net_ok {
        return Ok(unreachable_report());
    }

    let domain = proxy_builder(port, Some(password), "http")?
        .redirect(reqwest::redirect::Policy::none())
        .build()?;

    let (
        github,
        cf,
        info_resp,
        gpt,
        claude,
        ga,
        ca,
        m_yt,
        m_gemini,
        m_disney,
        m_tiktok,
        google,
        google_api,
        netflix,
        ping,
    ) = tokio::join!(
        async {
            client
                .head("https://github.com")
                .send()
                .await
                .ok()
                .map(|r| r.status().as_u16())
        },
        trace(&client, "https://1.1.1.1/cdn-cgi/trace"),
        client
            .get("https://ipinfo.io/json")
            .header(reqwest::header::USER_AGENT, "curl/8.7.1")
            .send(),
        async {
            match trace(&client, "https://chatgpt.com/cdn-cgi/trace").await {
                Some(v) => Some(v),
                None => trace(&client, "https://api.openai.com/cdn-cgi/trace").await,
            }
        },
        trace(&client, "https://claude.ai/cdn-cgi/trace"),
        api(&client, "https://api.openai.com/v1/models"),
        api(&client, "https://api.anthropic.com/v1/models"),
        clash_verge_media_unlock::check_media_unlock_item(&client, "YouTube Premium"),
        clash_verge_media_unlock::gemini_web(&client),
        clash_verge_media_unlock::check_media_unlock_item(&client, "Disney+"),
        clash_verge_media_unlock::check_media_unlock_item(&client, "TikTok"),
        probe_google(&domain, port, password),
        probe_gemini(&domain, port, password, gemini_key),
        clash_verge_media_unlock::netflix_catalog(&client),
        client.head("https://ping0.cc").send(),
    );
    let ip = cf.as_ref().map(|v| v.0);
    let loc = cf.as_ref().map(|v| v.1.as_str());
    let colo = cf.as_ref().map(|v| v.2.as_str());
    let info = info_resp.ok();
    let info_status = info.as_ref().map(|r| r.status().as_u16());
    let info = if let Some(r) = info.filter(|r| r.status().is_success()) {
        r.json::<Value>().await.unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let info_pair = info["country"]
        .as_str()
        .filter(|s| s.len() == 2)
        .zip(info["ip"].as_str().and_then(|s| s.parse::<IpAddr>().ok()));
    let fallback = if info_pair.is_none() {
        cache.lock().await.request(&client, None).await
    } else {
        None
    };
    let pair = info_pair.or_else(|| {
        let v = fallback.as_ref()?;
        Some((v["countryCode"].as_str()?, v["query"].as_str()?.parse::<IpAddr>().ok()?))
    });
    let ordinary = pair.map(|p| p.0);
    let ordinary_ip = pair.map(|p| p.1);
    let base = ordinary_ip.or(ip);
    let geo = if let Some(ip) = base {
        cache.lock().await.lookup(&client, ip).await.unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let gpt_country = gpt.as_ref().map(|v| v.1.as_str());
    let claude_country = claude.as_ref().map(|v| v.1.as_str());
    let media = vec![
        m_yt.map_err(anyhow::Error::msg)?,
        m_gemini.unlock_item(),
        m_disney.map_err(anyhow::Error::msg)?,
        m_tiktok.map_err(anyhow::Error::msg)?,
    ];
    let yt = media[0]
        .region
        .as_deref()
        .map(|r| r.trim_start_matches(|c: char| !c.is_ascii()));
    let (google_state, google_status, google_reason, google_domain) = google?;
    let (api_status, api_state, api_domain) = google_api?;
    let gemini_ok = match api_state {
        Some("ok") => Some(true),
        Some("region_denied") => Some(false),
        _ => None,
    };
    let gemini_points = gemini_ok.map(|ok| u8::from(ok) * 10);
    let nf: u8 = match netflix.status() {
        "Yes" => 3,
        "Originals Only" => 1,
        _ => 0,
    };
    let yt_points: u8 = if media[0].status == "Yes" && yt != Some("CN") {
        2
    } else {
        0
    };
    let disney_points: u8 = 2 * u8::from(media[2].status == "Yes");
    let tiktok_points: u8 = 2 * u8::from(media[3].status == "Yes");
    let (drift, consistent) = consistency([ordinary, loc, gpt_country, claude_country]);
    let blocked = ping.as_ref().err().is_some_and(reset);
    let latency = latency_points(ms);
    let base_points: u8 = 10 + latency;
    let (ip_class, attr_points) = if base.is_some() {
        classify_ip_class(&geo, info["org"].as_str())
    } else {
        ("unknown", 0)
    };
    let gpt_points = ai(OPENAI, gpt_country, ga.0);
    let claude_points = ai(ANTHROPIC, claude_country, ca.0);
    let mut scores = [
        points("base", &[(Some(base_points), 25)]),
        points("attributes", &[(Some(attr_points), 30)]),
        points(
            "ai",
            &[(gemini_points, 10), (Some(gpt_points), 10), (Some(claude_points), 10)],
        ),
        points(
            "link",
            &[
                (Some(consistent), 6),
                (Some(nf), 3),
                (Some(yt_points), 2),
                (Some(disney_points), 2),
                (Some(tiktok_points), 2),
            ],
        ),
    ];
    scores[0].reason = "linkConditions";
    scores[0].evidence = format!(
        "外网连通 10/10 · 延迟 {} ms ({latency}/15)",
        ms.map(|n| n.to_string()).unwrap_or_else(|| "超时".into())
    );
    scores[1].reason = match ip_class {
        "isp" => "unmarked",
        "hosting" => "hosting",
        "proxy" => "proxy",
        _ => "unmeasured",
    };
    scores[1].evidence = format!(
        "{} · {}",
        geo["isp"].as_str().or_else(|| info["org"].as_str()).unwrap_or("—"),
        ip_class
    );
    scores[2].reason = "aiConditions";
    scores[2].evidence = format!(
        "Gemini {}/10 · GPT {gpt_points}/10 · Claude {claude_points}/10",
        gemini_points.map_or_else(|| "—".into(), |n| n.to_string())
    );
    scores[3].reason = "linkConditions";
    scores[3].evidence = format!(
        "一致 {consistent}/6 · NF {nf}/3 · YT {yt_points}/2 · Disney {disney_points}/2 · TikTok {tiktok_points}/2"
    );
    let total: u8 = scores.iter().map(|p| p.earned).sum();
    Ok(json!({
        "unreachable":false, "score_min":total,"score_max":total + scores[2].unknown,"scores":scores,
        "ms":ms,"ip":base.map(masked),
        "country":geo["countryCode"].as_str().or(ordinary).or(loc),
        "asn":geo["as"].as_str().or_else(||info["org"].as_str()),"isp":geo["isp"],"city":geo["city"],
        "hosting":if ip_class == "hosting" { Value::Bool(true) } else if ip_class == "isp" { Value::Bool(false) } else { geo["hosting"].clone() },
        "proxy":geo["proxy"],
        "ip_class":ip_class,
        "ordinary":ordinary,"ordinary_ip":ordinary_ip.map(masked),"info_status":info_status,"cf_source":"1.1.1.1","cf":loc,"cf_ip":ip.map(masked),"colo":colo,
        "gpt":gpt_country,"claude":claude_country,
        "gpt_ip":gpt.as_ref().map(|v|masked(v.0)),"claude_ip":claude.as_ref().map(|v|masked(v.0)),
        "gpt_status":ga.1,"claude_status":ca.1,
        "gpt_ok":gpt_points >= 5,"claude_ok":claude_points >= 5,"gemini_ok":gemini_ok,
        "gemini_region":m_gemini.region,"gemini_web_reason":m_gemini.reason,
        "google_ipv4_state":google_state,"google_domain_state":google_domain,"google_reason":google_reason,"google_status":google_status,
        "google_api":api_status,"gemini_api_state":api_state,"gemini_api_domain_state":api_domain,"challenge":match google_state { "challenge" => Some(true), "ok" | "hkredirect" => Some(false), _ => None },"restricted":google_state == "hkredirect",
        "drift":drift,"consistent":consistent,"ping_reset":blocked,"ping_status":ping.ok().map(|r|r.status().as_u16()),
        "netflix":netflix,"nf":nf,"media":media,"github":github,
        "checked_at":chrono::Utc::now().timestamp_millis(),"score_version":11
    }))
}

pub fn apply_entry(report: &mut Value, entry: &std::collections::BTreeSet<String>, db_available: bool) {
    report["entry_countries"] = json!(entry);
    report["entry_db_available"] = json!(db_available);
    if report["unreachable"].as_bool() == Some(true) {
        return;
    }
    let is_cn_relay = entry.len() == 1 && entry.contains("CN");
    if !is_cn_relay {
        return;
    }
    if let Some(link) = report["scores"].as_array_mut().and_then(|arr| arr.get_mut(3))
        && let Some(earned) = link["earned"].as_u64()
    {
        link["earned"] = json!(earned.saturating_sub(2));
    }
    let adjusted: u64 = report["scores"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|s| s["earned"].as_u64()).sum())
        .unwrap_or(0);
    report["score_min"] = json!(adjusted);
    report["score_max"] = json!(adjusted + report["scores"][2]["unknown"].as_u64().unwrap_or(0));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn google_first_redirect_matches_exact_query_pair() -> Result<()> {
        for (target, expected) in [
            (
                "https://www.google.com/url?pref=hkredirect&q=https://www.google.com.hk/",
                "hkredirect",
            ),
            (
                "https://consent.google.com/?continue=https://www.google.com/",
                "unknown",
            ),
            ("https://www.google.com.hk/", "unknown"),
            ("https://www.google.com/?q=pref%3Dhkredirect", "unknown"),
            ("https://www.google.com/?pref=hkredirected", "unknown"),
            ("https://www.google.com/sorry/index", "challenge"),
        ] {
            let url = reqwest::Url::parse(target)?;
            assert_eq!(google_redirect(302, Some(&url)), expected);
        }
        Ok(())
    }

    #[test]
    fn count_tokens_requires_explicit_evidence() {
        for (status, body, expected) in [
            (200, json!({"totalTokens": 1}), "ok"),
            (200, json!({}), "error"),
            (
                400,
                json!({"error":{"message":"User location is not supported for the API use."}}),
                "region_denied",
            ),
            (
                400,
                json!({"error":{"message":"model requires a region parameter"}}),
                "error",
            ),
            (
                400,
                json!({"error":{"details":[{}, {"reason":"API_KEY_INVALID"}]}}),
                "invalid_key",
            ),
            (401, Value::Null, "invalid_key"),
            (429, Value::Null, "rate_limited"),
        ] {
            assert_eq!(gemini_api_state(status, &body), expected);
        }
    }

    #[tokio::test]
    async fn ipv4_probe_sends_literal_in_authenticated_socks_connect() -> Result<()> {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let ip = Ipv4Addr::new(192, 0, 2, 42);
        let client = ipv4_client(listener.local_addr()?.port(), "test", "www.google.com", ip)?;
        let handshake = async {
            let (mut stream, _) = listener.accept().await?;
            assert_eq!(stream.read_u8().await?, 5);
            let mut methods = vec![0; usize::from(stream.read_u8().await?)];
            stream.read_exact(&mut methods).await?;
            assert!(methods.contains(&2));
            stream.write_all(&[5, 2]).await?;
            assert_eq!(stream.read_u8().await?, 1);
            for expected in [b"audit".as_slice(), b"test"] {
                let mut field = vec![0; usize::from(stream.read_u8().await?)];
                stream.read_exact(&mut field).await?;
                assert_eq!(field, expected);
            }
            stream.write_all(&[1, 0]).await?;
            let mut connect = [0; 10];
            stream.read_exact(&mut connect).await?;
            assert_eq!(&connect[..4], &[5, 1, 0, 0x01]);
            assert_eq!(connect[4..8], ip.octets());
            assert_eq!(u16::from_be_bytes([connect[8], connect[9]]), 443);
            Ok::<_, std::io::Error>(())
        };
        let (observed, _) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(3), handshake),
            client.get(GOOGLE_HOME).send()
        );
        observed??;
        Ok(())
    }

    #[test]
    fn latency_boundaries() {
        assert_eq!(
            [None, Some(149), Some(150), Some(800)].map(latency_points),
            [0, 15, 12, 1]
        );
    }
    #[test]
    fn missing_flags_and_partial_ai_produce_definite_scores() {
        assert_eq!(classify_ip_class(&json!({"proxy":true}), None), ("proxy", 6));
        assert_eq!(
            classify_ip_class(&json!({"hosting":false,"isp":"Nearoute Limited"}), None),
            ("hosting", 18)
        );
        assert_eq!(
            classify_ip_class(&json!({"hosting":false,"isp":"Chunghwa Telecom Co., Ltd."}), None),
            ("isp", 30)
        );
        let p = points(
            "ai",
            &[
                (Some(ai(OPENAI, Some("US"), Some(true))), 10),
                (Some(ai(OPENAI, Some("US"), None)), 10),
            ],
        );
        assert_eq!((p.earned, p.unknown, p.possible), (15, 0, 20));
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use anyhow::Context as _;
    #[tokio::test]
    async fn cached_ips_survive_quota_cooldown_and_new_ips_do_not_send() -> Result<()> {
        let ip = "192.0.2.1".parse()?;
        let mut cache = IpCache {
            next: Some(Instant::now() + Duration::from_secs(20)),
            entries: HashMap::from([(ip, json!({"hosting":true}))]),
        };
        let client = client(1, None)?;
        assert_eq!(
            cache.lookup(&client, ip).await.context("Missing cached ip")?["hosting"],
            true
        );
        assert!(cache.lookup(&client, "192.0.2.2".parse()?).await.is_none());
        assert_eq!(cache.entries.len(), 1);
        Ok(())
    }
    #[test]
    fn parse_trace_masks_both_ip_families() -> Result<()> {
        let trace = "colo=NRT\nip=192.0.2.4\nloc=JP\n";
        assert_eq!(field(trace, "loc"), Some("JP"));
        assert_eq!(masked(field(trace, "ip").context("Missing ip")?.parse()?), "192.0.2.x");
        assert_eq!(masked("2001:db8:2::1".parse()?), "2001:db8:2::/48");
        assert_eq!(ai(OPENAI, Some("GB"), Some(true)), 10);
        assert_eq!(ai(ANTHROPIC, Some("CN"), Some(true)), 0);
        Ok(())
    }
}
