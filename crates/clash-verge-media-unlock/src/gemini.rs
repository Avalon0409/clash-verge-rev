use reqwest::Client;
use serde::Serialize;

use super::UnlockItem;

pub(crate) const GEMINI_NAME: &str = "Gemini";
const BLOCKED_CODES: [&str; 9] = ["CHN", "RUS", "BLR", "CUB", "IRN", "PRK", "SYR", "HKG", "MAC"];
const REGION_MARKER: &str = ",2,1,200,\"";

#[derive(Debug, Clone, Serialize)]
pub struct GeminiWeb {
    pub supported: Option<bool>,
    pub region: Option<String>,
    pub reason: String,
    pub http_status: Option<u16>,
}

fn alpha3_to_alpha2(code: &str) -> String {
    rust_iso3166::from_alpha3(code)
        .map(|country| country.alpha2.to_owned())
        .unwrap_or_else(|| code.to_owned())
}

pub async fn gemini_web(client: &Client) -> GeminiWeb {
    let response = match client
        .get("https://gemini.google.com/")
        .header("Accept-Language", "en-US,en;q=0.9")
        .send()
        .await
    {
        Ok(res) => res,
        Err(err) => {
            let reason = if err.is_timeout() {
                "连接超时"
            } else if err.is_redirect() {
                "重定向异常"
            } else if err.is_connect() {
                "节点建连失败"
            } else {
                "请求被中断"
            };
            return GeminiWeb {
                supported: Some(false),
                region: None,
                reason: reason.into(),
                http_status: None,
            };
        }
    };

    let status = response.status().as_u16();
    let final_url = response.url().as_str().to_owned();
    if status == 429 || final_url.contains("/sorry") {
        return GeminiWeb {
            supported: Some(false),
            region: None,
            reason: "触发 Google 人机验证".into(),
            http_status: Some(status),
        };
    }

    let Ok(body) = response.text().await else {
        return GeminiWeb {
            supported: Some(false),
            region: None,
            reason: "读取响应超时".into(),
            http_status: Some(status),
        };
    };

    parse_page(&body, &final_url, status)
}

fn parse_page(body: &str, final_url: &str, status: u16) -> GeminiWeb {
    let code3 = body
        .split_once(REGION_MARKER)
        .and_then(|(_, rest)| rest.get(..3))
        .filter(|code| code.bytes().all(|c| c.is_ascii_uppercase()));

    let region = code3.map(alpha3_to_alpha2);
    let lower = body.to_ascii_lowercase();
    let explicitly_unsupported = final_url.contains("/faq")
        || lower.contains("not available in your country")
        || lower.contains("currently isn't supported in your country")
        || lower.contains("isn't supported in your country");

    if explicitly_unsupported || code3.is_some_and(|code| BLOCKED_CODES.contains(&code)) {
        let reason = match region.as_deref() {
            Some(r) => format!("地区不支持 ({r})"),
            None => "地区不支持".into(),
        };
        return GeminiWeb {
            supported: Some(false),
            region,
            reason,
            http_status: Some(status),
        };
    }

    if body.contains("45631641\\\":true") || body.contains("45631641\":true") {
        return GeminiWeb {
            supported: Some(true),
            region,
            reason: "网页端可用".into(),
            http_status: Some(status),
        };
    }

    GeminiWeb {
        supported: None,
        region,
        reason: if status >= 400 {
            format!("HTTP {status}")
        } else {
            "网页可用性未确认".into()
        },
        http_status: Some(status),
    }
}

pub(super) async fn check_gemini(client: &Client) -> UnlockItem {
    gemini_web(client).await.unlock_item()
}

impl GeminiWeb {
    pub fn unlock_item(&self) -> UnlockItem {
        let status = match self.supported {
            Some(true) => "Yes",
            Some(false) if self.reason.contains("地区不支持") => "Unsupported Country/Region",
            Some(false) if self.reason.contains("连接") || self.reason.contains("超时") => {
                "Failed (Network Connection)"
            }
            Some(false) => "No",
            None => "Unknown",
        };
        UnlockItem::checked(
            GEMINI_NAME,
            status,
            self.region.as_deref().map(UnlockItem::region_label),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_region_with_false_flag_is_unconfirmed() {
        let page = parse_page(r#",2,1,200,"DEU","45631641":false"#, "https://gemini.google.com/", 200);
        assert_eq!(page.region.as_deref(), Some("DE"));
        assert_eq!(page.supported, None);
        assert_eq!(page.unlock_item().status, "Unknown");
    }
}
