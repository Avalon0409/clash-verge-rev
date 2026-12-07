use std::time::Duration;

use reqwest::{Client, Url};
use serde::Serialize;

use super::UnlockItem;

pub(crate) const NETFLIX_NAME: &str = "Netflix";

#[derive(Serialize)]
pub struct NetflixTitle {
    pub title_id: &'static str,
    pub http_status: Option<u16>,
    pub catalog_page: bool,
    pub region: Option<String>,
}

#[derive(Serialize)]
pub struct NetflixCatalog {
    pub licensed: NetflixTitle,
    pub original: NetflixTitle,
}

impl NetflixCatalog {
    pub fn status(&self) -> &'static str {
        if self.licensed.catalog_page {
            "Yes"
        } else if self.licensed.http_status == Some(404) && self.original.catalog_page {
            "Originals Only"
        } else if self.licensed.http_status == Some(404) && self.original.http_status == Some(404) {
            "No"
        } else {
            "Failed"
        }
    }
}

fn observe_title(id: &'static str, response: Option<(u16, &Url)>) -> NetflixTitle {
    let mut result = NetflixTitle {
        title_id: id,
        http_status: response.map(|(status, _)| status),
        catalog_page: false,
        region: None,
    };
    if let Some((200, url)) = response
        && url.host_str() == Some("www.netflix.com")
        && url.path().trim_end_matches('/').ends_with(&format!("/title/{id}"))
    {
        result.catalog_page = true;
        result.region = url.path_segments().and_then(|mut path| {
            let code = path.next()?.split('-').next()?.to_ascii_uppercase();
            rust_iso3166::from_alpha2(&code).map(|country| country.alpha2.to_owned())
        });
    }
    result
}

async fn check_title(client: &Client, id: &'static str) -> NetflixTitle {
    let response = client
        .get(format!("https://www.netflix.com/title/{id}"))
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .ok();
    observe_title(id, response.as_ref().map(|r| (r.status().as_u16(), r.url())))
}

pub async fn netflix_catalog(client: &Client) -> NetflixCatalog {
    let (licensed, original) = tokio::join!(check_title(client, "81280792"), check_title(client, "80018499"));
    NetflixCatalog { licensed, original }
}

pub(super) async fn check_netflix(client: &Client) -> UnlockItem {
    let catalog = netflix_catalog(client).await;
    let region = catalog.licensed.region.as_ref().or(catalog.original.region.as_ref());
    UnlockItem::checked(
        NETFLIX_NAME,
        catalog.status(),
        region.map(|code| UnlockItem::region_label(code)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_title_pages_establish_catalog_access() -> Result<(), Box<dyn std::error::Error>> {
        let original = Url::parse("https://www.netflix.com/jp-en/title/80018499")?;
        let login = Url::parse("https://www.netflix.com/login")?;
        let mut catalog = NetflixCatalog {
            licensed: observe_title("81280792", Some((200, &login))),
            original: observe_title("80018499", Some((200, &original))),
        };
        assert_eq!(catalog.status(), "Failed");
        assert_eq!(catalog.original.region.as_deref(), Some("JP"));
        catalog.licensed = observe_title("81280792", Some((404, &login)));
        assert_eq!(catalog.status(), "Originals Only");
        let licensed = Url::parse("https://www.netflix.com/title/81280792")?;
        catalog.licensed = observe_title("81280792", Some((200, &licensed)));
        assert_eq!(catalog.status(), "Yes");
        assert!(catalog.licensed.region.is_none());
        Ok(())
    }
}
