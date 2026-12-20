//! What delivery knows about ads and zones. Built from the database and never changed afterwards.

use std::sync::Arc;

use chrono::{DateTime, Utc};

use crate::capping::CapRule;
use crate::select::{HasOdds, Odds, Pool};
use crate::targeting::Targeting;
use crate::vast::Video;

#[derive(Debug, Clone)]
pub struct Ad {
    pub id: i64,
    pub campaign_id: i64,
    pub advertiser_id: i64,
    /// Banner and campaign are running. Other ads are only kept to resolve late clicks.
    pub active: bool,
    pub ends_at: Option<DateTime<Utc>>,
    pub creative: Creative,
    /// File type of an image, such as `png`.
    pub format: String,
    /// Prepared by `request::normalise_keywords`.
    pub keywords: String,
    pub width: i32,
    pub height: i32,
    pub click_url: String,
    pub target: String,
    pub alt: String,
    /// Text of a text ad, or the text below an image.
    pub body: String,
    pub prepend: String,
    pub append: String,
    pub iframe_friendly: bool,
    pub targeting: Arc<Targeting>,
    pub cap: CapRule,
    pub campaign_cap: CapRule,
    pub show_capped_without_cookie: bool,
    /// All ads of the campaign are shown together on a page.
    pub companion: bool,
    /// The advertiser wants at most one of its campaigns on a page.
    pub one_campaign_per_page: bool,
    /// Seconds in which a conversion counts after a view or click. Views are only remembered if
    /// the campaign has a tracker, so `view_window` is 0 without one.
    pub view_window: u32,
    pub click_window: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Creative {
    Image(ImageSource),
    Html(String),
    /// Directory of an unpacked HTML5 archive.
    Html5(String),
    Text,
    /// Only for players. `file` and `html` are the content of an overlay.
    Video {
        video: Box<Video>,
        /// Path of the video, if it was uploaded.
        video_file: String,
        file: String,
        html: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    /// Path of an uploaded file.
    File(String),
    Url(String),
}

impl Creative {
    /// Whether a browser would block or warn about the creative on a secure page. Revive's
    /// `html_ssl_unsafe` and `url_ssl_unsafe`.
    pub fn is_insecure(&self) -> bool {
        match self {
            Self::Image(ImageSource::Url(url)) => {
                url.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("http:"))
            }
            Self::Html(code) => loads_insecure_source(code),
            _ => false,
        }
    }
}

/// Finds `src="http:` in any spelling.
fn loads_insecure_source(code: &str) -> bool {
    let code = code.to_ascii_lowercase();
    code.match_indices("src").any(|(i, _)| {
        let Some(value) = code[i + 3..].trim_start().strip_prefix('=') else {
            return false;
        };
        let value = value.trim_start();
        value.strip_prefix(['"', '\'']).is_some_and(|value| value.starts_with("http:"))
    })
}

/// An ad as linked to one zone, with the odds it has there.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub ad: Arc<Ad>,
    pub odds: Odds,
    pub insecure: bool,
}

impl Candidate {
    pub fn new(ad: Arc<Ad>, odds: Odds) -> Self {
        let insecure = ad.creative.is_insecure();
        Self { ad, odds, insecure }
    }
}

impl HasOdds for Candidate {
    fn odds(&self) -> &Odds {
        &self.odds
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneKind {
    Banner,
    Interstitial,
    Popup,
    Text,
    Email,
    Video,
}

/// Whether the manager that owns a zone may deliver ads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountState {
    Active,
    Paused,
    Inactive,
}

#[derive(Debug, Clone)]
pub struct Zone {
    pub id: i64,
    pub website_id: i64,
    pub kind: ZoneKind,
    pub account: AccountState,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub cap: CapRule,
    pub show_capped_without_cookie: bool,
    /// Zone to try next if this one has nothing to show.
    pub chain: Option<i64>,
    pub prepend: String,
    pub append: String,
    /// Output `prepend` and `append` even if the zone shows no ad.
    pub append_always: bool,
    pub fallback: Option<FallbackImage>,
    pub pool: Pool<Candidate>,
}

/// Image shown when there is no ad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackImage {
    pub image_url: String,
    pub click_url: String,
}

#[cfg(test)]
pub(crate) fn test_ad(id: i64, creative: Creative) -> Ad {
    Ad {
        id,
        campaign_id: id * 10,
        advertiser_id: id * 100,
        active: true,
        ends_at: None,
        creative,
        format: String::new(),
        keywords: String::new(),
        width: 468,
        height: 60,
        click_url: "https://shop.example/".into(),
        target: String::new(),
        alt: String::new(),
        body: String::new(),
        prepend: String::new(),
        append: String::new(),
        iframe_friendly: true,
        targeting: Arc::default(),
        cap: CapRule::default(),
        campaign_cap: CapRule::default(),
        show_capped_without_cookie: false,
        companion: false,
        one_campaign_per_page: false,
        view_window: 0,
        click_window: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insecure_creatives_are_recognised() {
        let html = |code: &str| Creative::Html(code.into()).is_insecure();
        assert!(html("<img src='http://example.com/a.png'>"));
        assert!(html("<IMG SRC = \"HTTP://example.com/a.png\">"));
        assert!(!html("<img src='https://example.com/a.png'>"));
        assert!(!html("<a href='http://example.com/'>x</a>"));
        assert!(!html("<img src='//example.com/a.png'> http: src"));

        let url = |url: &str| Creative::Image(ImageSource::Url(url.into())).is_insecure();
        assert!(url("http://example.com/a.png"));
        assert!(!url("https://example.com/a.png"));
        assert!(!url(""));
    }
}
