use anyhow::Result;
use reqwest::{Client, Proxy};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    error::Error as _,
    net::IpAddr,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

pub fn client(port: u16, password: Option<&str>) -> Result<Client> {
    let mut proxy = Proxy::all(format!("http://127.0.0.1:{port}"))?;
    if let Some(password) = password {
        proxy = proxy.basic_auth("audit", password);
    }
    Ok(Client::builder()
        .no_proxy()
        .proxy(proxy)
        .http1_only()
        .cookie_store(true)
        .timeout(Duration::from_secs(12))
        .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .build()?)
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
        "gpt_ok": false, "claude_ok": false, "gemini_ok": false,
        "gemini_region": null, "gemini_reason": "外网不通",
        "google_country": null, "google_status": null,
        "google_api": null, "gemini_api_state": null, "challenge": null, "restricted": false,
        "drift": false, "consistent": 0, "ping_reset": false, "ping_status": null,
        "netflix": {
            "licensed": { "title_id": "81280792", "http_status": null, "catalog_page": false, "region": null },
            "original": { "title_id": "80018499", "http_status": null, "catalog_page": false, "region": null }
        },
        "nf": 0, "media": [], "github": null,
        "checked_at": chrono::Utc::now().timestamp_millis(), "score_version": 10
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
fn parse_play_region(html: &str) -> Option<String> {
    for key in ["\"zQmIje\":\"", "\"fjF0tb\":\""] {
        if let Some((_, after)) = html.split_once(key) {
            let bytes = after.as_bytes();
            if bytes.len() >= 3
                && bytes[0].is_ascii_uppercase()
                && bytes[1].is_ascii_uppercase()
                && bytes[2] == b'"'
            {
                return Some(after[..2].to_owned());
            }
        }
    }
    None
}

async fn inspect_google_play(resp: Option<reqwest::Response>) -> (Option<u16>, Option<bool>, Option<String>) {
    let Some(mut r) = resp else {
        return (None, None, None);
    };
    let status = r.status().as_u16();
    let challenge = if status == 429 || r.url().path().contains("/sorry") {
        Some(true)
    } else if r.status().is_success() {
        Some(false)
    } else {
        None
    };
    if !r.status().is_success() {
        return (Some(status), challenge, None);
    }
    let mut buf = Vec::with_capacity(65536);
    while buf.len() < 262_144 {
        match r.chunk().await {
            Ok(Some(chunk)) => {
                buf.extend_from_slice(&chunk);
                let text = String::from_utf8_lossy(&buf);
                if let Some(region) = parse_play_region(&text) {
                    return (Some(status), challenge, Some(region));
                }
            }
            _ => break,
        }
    }
    let region = parse_play_region(&String::from_utf8_lossy(&buf));
    (Some(status), challenge, region)
}

fn resolve_google_region(
    play_region: Option<String>,
    yt_region: Option<&str>,
    gemini_region: Option<&str>,
) -> (Option<String>, bool) {
    let cn_restricted = play_region.as_deref() == Some("CN")
        || yt_region == Some("CN")
        || gemini_region == Some("CN");
    if cn_restricted {
        (Some("CN".to_owned()), true)
    } else {
        (play_region, false)
    }
}

const GEMINI_COUNT_TOKENS_URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.5-flash-lite:countTokens";

async fn check_gemini_api(client: &Client, api_key: Option<&str>) -> (Option<u16>, Option<&'static str>) {
    let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) else {
        return (None, None);
    };
    let Ok(resp) = client
        .post(GEMINI_COUNT_TOKENS_URL)
        .header("x-goog-api-key", key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(r#"{"contents":[{"parts":[{"text":"a"}]}]}"#)
        .send()
        .await
    else {
        return (None, Some("error"));
    };
    let status = resp.status().as_u16();
    if status == 429 {
        return (Some(status), Some("rate_limited"));
    }
    let body = resp.json::<Value>().await.unwrap_or(Value::Null);
    if status == 200 && body["totalTokens"].is_number() {
        return (Some(status), Some("ok"));
    }
    let msg = body["error"]["message"].as_str().unwrap_or("").to_ascii_lowercase();
    let reason = body["error"]["details"]
        .as_array()
        .and_then(|arr| arr.iter().find_map(|d| d["reason"].as_str()))
        .unwrap_or("");
    let state = if msg.contains("location is not supported") || msg.contains("region") {
        "region_denied"
    } else if msg.contains("api key not valid")
        || msg.contains("api key expired")
        || reason == "API_KEY_INVALID"
        || status == 401
    {
        "invalid_key"
    } else {
        "error"
    };
    (Some(status), Some(state))
}

fn resolve_gemini_access(
    web_supported: Option<bool>,
    web_region: Option<&str>,
    web_reason: &str,
    api_state: Option<&'static str>,
    challenge: Option<bool>,
    cn_restricted: bool,
) -> (bool, String, u8) {
    let web_region_denied = matches!(web_region, Some("CN" | "HK"));
    let web_ok = !web_region_denied && web_supported == Some(true);
    match api_state {
        Some("region_denied") => {
            let reason = if web_ok {
                "仅网页可用 · API 地区不支持（反重力不可用）".to_owned()
            } else {
                "API 地区不支持（反重力不可用）".to_owned()
            };
            (false, reason, 0)
        }
        Some("ok") => {
            let reason = if web_ok {
                "网页端与 API 均可用（支持反重力）".to_owned()
            } else {
                "API 实测可用（支持反重力）".to_owned()
            };
            let pts = if challenge == Some(true) { 6 } else { 10 };
            (true, reason, pts)
        }
        _ => {
            if web_ok && cn_restricted {
                let mut reason = "仅网页分流可用 · Google 定位 CN（App / 反重力大概率不可用，建议开启 API 实测）".to_owned();
                if api_state == Some("invalid_key") {
                    reason = format!("{reason} · Gemini API Key 无效");
                } else if api_state == Some("rate_limited") {
                    reason = format!("{reason} · API 限流");
                }
                return (false, reason, 3);
            }
            let mut reason = if web_region_denied && !web_reason.contains("地区不支持") {
                format!("地区不支持 ({})", web_region.unwrap_or(""))
            } else {
                web_reason.to_owned()
            };
            if api_state == Some("invalid_key") {
                reason = format!("{reason} · Gemini API Key 无效");
            } else if api_state == Some("rate_limited") {
                reason = format!("{reason} · API 限流");
            }
            let pts = if !web_ok {
                0
            } else if challenge == Some(true) {
                6
            } else {
                10
            };
            (web_ok, reason, pts)
        }
    }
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
        client
            .get("https://play.google.com/store/games?hl=en")
            .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
            .header(
                reqwest::header::COOKIE,
                "SOCS=CAISNQgDEitib3FfaWRlbnRpdHlmcm9udGVuZHVpc2VydmVyXzIwMjMwODI5LjA3X3AxGgJlbiADGgYIgJnPpwY; CONSENT=YES+cb",
            )
            .send(),
        check_gemini_api(&client, gemini_key),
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
    let gemini_item = clash_verge_media_unlock::UnlockItem::checked(
        "Gemini",
        match m_gemini.supported {
            Some(true) => "Yes",
            Some(false) if m_gemini.reason.contains("地区不支持") => "Unsupported Country/Region",
            Some(false) => "No",
            None => "Failed",
        },
        m_gemini
            .region
            .as_deref()
            .map(clash_verge_media_unlock::UnlockItem::region_label),
    );
    let media = vec![
        m_yt.map_err(anyhow::Error::msg)?,
        gemini_item,
        m_disney.map_err(anyhow::Error::msg)?,
        m_tiktok.map_err(anyhow::Error::msg)?,
    ];
    let yt = media[0]
        .region
        .as_deref()
        .map(|r| r.trim_start_matches(|c: char| !c.is_ascii()));
    let (google_http_status, challenge, play_region) = inspect_google_play(google.ok()).await;
    let (google_status, gemini_api_state) = google_api;
    let (google_country, cn_restricted) = resolve_google_region(play_region, yt, m_gemini.region.as_deref());
    let restricted = cn_restricted;
    let (gemini_ok, gemini_reason, gemini_points) = resolve_gemini_access(
        m_gemini.supported,
        m_gemini.region.as_deref(),
        &m_gemini.reason,
        gemini_api_state,
        challenge,
        cn_restricted,
    );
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
            &[
                (Some(gemini_points), 10),
                (Some(gpt_points), 10),
                (Some(claude_points), 10),
            ],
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
    scores[2].evidence = format!("Gemini {gemini_points}/10 · GPT {gpt_points}/10 · Claude {claude_points}/10");
    scores[3].reason = "linkConditions";
    scores[3].evidence = format!(
        "一致 {consistent}/6 · NF {nf}/3 · YT {yt_points}/2 · Disney {disney_points}/2 · TikTok {tiktok_points}/2"
    );
    let total: u8 = scores.iter().map(|p| p.earned).sum();
    Ok(json!({
        "unreachable":false, "score_min":total,"score_max":total,"scores":scores,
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
        "gemini_region":m_gemini.region,"gemini_reason":gemini_reason,
        "google_country":google_country,"google_status":google_http_status,
        "google_api":google_status,"gemini_api_state":gemini_api_state,"challenge":challenge,"restricted":restricted,
        "drift":drift,"consistent":consistent,"ping_reset":blocked,"ping_status":ping.ok().map(|r|r.status().as_u16()),
        "netflix":netflix,"nf":nf,"media":media,"github":github,
        "checked_at":chrono::Utc::now().timestamp_millis(),"score_version":10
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
    report["score_max"] = json!(adjusted);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gemini_api_probe_overrides_false_green_web_unlock() {
        // Web says JP ok, but countTokens API returns region_denied -> must fail with 0 pts
        let (ok, reason, pts) = resolve_gemini_access(
            Some(true),
            Some("JP"),
            "网页端可用",
            Some("region_denied"),
            Some(false),
            false,
        );
        assert!(!ok);
        assert_eq!(pts, 0);
        assert!(reason.contains("API 地区不支持"));

        // Both web and API ok -> 10 pts (even if Google Play says CN, verified API wins)
        let (ok2, _, pts2) = resolve_gemini_access(Some(true), Some("TW"), "网页端可用", Some("ok"), Some(false), true);
        assert!(ok2);
        assert_eq!(pts2, 10);

        // No API key, web routed to SG, but Google Play mapped to CN -> downgraded warning with low score
        let (ok_cn, reason_cn, pts_cn) =
            resolve_gemini_access(Some(true), Some("SG"), "网页端可用", None, Some(false), true);
        assert!(!ok_cn);
        assert_eq!(pts_cn, 3);
        assert!(reason_cn.contains("Google 定位 CN"));

        // Invalid key does not falsely penalize a non-CN web-available node
        let (ok3, reason3, pts3) = resolve_gemini_access(
            Some(true),
            Some("SG"),
            "网页端可用",
            Some("invalid_key"),
            Some(false),
            false,
        );
        assert!(ok3);
        assert_eq!(pts3, 10);
        assert!(reason3.contains("Key 无效"));
    }
    #[test]
    fn google_play_region_parsing_distinguishes_overseas_hk_and_cn() {
        let jp_html = r#"<script>window.WIZ_global_data = {"GWsdKe":"en","fjF0tb":"JP","zQmIje":"JP"};</script>"#;
        let hk_html = r#"<script>window.WIZ_global_data = {"GWsdKe":"en","fjF0tb":"HK","zQmIje":"HK"};</script>"#;
        let cn_html = r#"<script>window.WIZ_global_data = {"GWsdKe":"en","fjF0tb":"CN","zQmIje":"CN"};</script>"#;
        assert_eq!(
            resolve_google_region(parse_play_region(jp_html), Some("JP"), Some("JP")),
            (Some("JP".into()), false)
        );
        assert_eq!(
            resolve_google_region(parse_play_region(hk_html), Some("HK"), Some("HK")),
            (Some("HK".into()), false)
        );
        // JP node with Gemini routed to SG, but Google Play mapped to CN -> CN restricted
        assert_eq!(
            resolve_google_region(parse_play_region(cn_html), None, Some("SG")),
            (Some("CN".into()), true)
        );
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
