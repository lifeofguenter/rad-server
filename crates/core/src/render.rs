//! Turns a selected ad into HTML, and builds the URLs that count its impressions and clicks.
//!
//! Rules from Revive's `adRender.php`. Macros are replaced in a single pass, so a value taken from
//! the request is never searched for macros itself, and every value is escaped for the place it
//! ends up in.

use std::borrow::Cow;
use std::collections::HashMap;

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use url::form_urlencoded;

use crate::model::{Ad, Creative, ImageSource};
use crate::signing::{Claim, Purpose, Signer, is_web_address};

/// Policy for pages with ad code: everything an ad needs, but no origin that it could act as.
pub const SANDBOX: &str = "sandbox allow-scripts allow-forms allow-popups \
    allow-popups-to-escape-sandbox allow-top-navigation-by-user-activation";

/// Where the ad server and uploaded files are reached, without a trailing slash.
#[derive(Debug, Clone, Copy)]
pub struct Endpoints<'a> {
    pub delivery: &'a str,
    pub files: &'a str,
}

/// Everything about a request that can show up in the output.
#[derive(Debug, Clone, Copy)]
pub struct Placement<'a> {
    pub zone_id: i64,
    pub website_id: i64,
    pub source: &'a str,
    pub page_url: &'a str,
    pub referrer: &'a str,
    /// Overrides the target window of the ad.
    pub target: &'a str,
    /// Click tracker of another ad server, put in front of the click URL.
    pub outer_click_url: &'a str,
    /// Request parameters, available as macros.
    pub params: &'a HashMap<String, String>,
    /// Show the text below an image.
    pub with_text: bool,
    /// Add the beacon that counts the impression.
    pub with_beacon: bool,
    pub log_clicks: bool,
    pub now: i64,
    pub random: &'a str,
    /// The `rel` attribute of links.
    pub rel: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub html: String,
    pub click_url: String,
    pub log_url: String,
}

pub struct Renderer<'a> {
    pub endpoints: Endpoints<'a>,
    pub signer: &'a Signer,
}

impl Renderer<'_> {
    /// `prepend` and `append` already include what the zone adds.
    pub fn render(&self, ad: &Ad, placement: &Placement, prepend: &str, append: &str) -> Rendered {
        let log_url = self.log_url(ad.id, placement);
        let values = Values { renderer: self, ad, placement, log_url: &log_url };
        let click_url = values.click_url(None);

        let link = |content: &str| {
            if ad.click_url.is_empty() {
                content.to_owned()
            } else {
                format!(
                    "<a href='{{clickurl_html}}' target='{{target}}' rel='{{rel}}'>{content}</a>"
                )
            }
        };
        let mut code = match &ad.creative {
            Creative::Image(source) => {
                let image = format!(
                    "<img src='{}' width='{}' height='{}' alt='{alt}' title='{alt}' border='0' />",
                    html(&self.image_url(source)),
                    ad.width,
                    ad.height,
                    alt = html(&ad.alt),
                );
                let text = if placement.with_text && !ad.body.is_empty() {
                    format!("<br />{}", link(&html(&ad.body)))
                } else {
                    String::new()
                };
                link(&image) + &text
            }
            Creative::Text if ad.body.is_empty() => String::new(),
            Creative::Text => link(&ad.body),
            Creative::Html(code) => code.clone(),
            Creative::Html5(directory) => html5_frame(
                &format!("{}/{directory}/index.html", self.endpoints.files),
                ad,
                placement.with_beacon,
            ),
            Creative::Video { .. } => String::new(),
        };
        // HTML that places the impression URL itself would otherwise be counted twice.
        let counts_itself = match ad.creative {
            Creative::Html(_) => code.contains("{logurl"),
            Creative::Html5(_) => true,
            _ => false,
        };
        if placement.with_beacon && !counts_itself {
            code.push_str(&beacon(&log_url, placement.random));
        }
        let html = values.expand(&format!("{prepend}{code}{append}"), Escaping::Html);
        Rendered { html, click_url, log_url }
    }

    pub fn image_url(&self, source: &ImageSource) -> String {
        match source {
            ImageSource::File(path) => self.file_url(path),
            ImageSource::Url(url) => url.clone(),
        }
    }

    /// Address of an uploaded file.
    pub fn file_url(&self, path: &str) -> String {
        format!("{}/{path}", self.endpoints.files)
    }

    /// URL that counts an impression. Ad id 0 counts a request that showed no ad.
    pub fn log_url(&self, ad_id: i64, placement: &Placement) -> String {
        let claim = Claim {
            purpose: Purpose::Impression,
            ad_id,
            zone_id: placement.zone_id,
            issued_at: placement.now,
        };
        let mut query = form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("b", &ad_id.to_string())
            .append_pair("z", &placement.zone_id.to_string())
            .append_pair("t", &placement.now.to_string())
            .append_pair("s", &self.signer.sign(&claim))
            .append_pair("cb", placement.random);
        format!("{}/view?{}", self.endpoints.delivery, query.finish())
    }

    /// URL that counts a click on an ad and leads to `destination`, or to that of the ad.
    pub fn click_url(&self, ad: &Ad, placement: &Placement, destination: Option<&str>) -> String {
        Values { renderer: self, ad, placement, log_url: "" }.click_url(destination)
    }

    /// URL that counts an event of a video player.
    pub fn event_url(&self, ad_id: i64, event: &str, placement: &Placement) -> String {
        let claim = Claim {
            purpose: Purpose::Video { event },
            ad_id,
            zone_id: placement.zone_id,
            issued_at: placement.now,
        };
        let mut query = form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("e", event)
            .append_pair("b", &ad_id.to_string())
            .append_pair("z", &placement.zone_id.to_string())
            .append_pair("t", &placement.now.to_string())
            .append_pair("s", &self.signer.sign(&claim));
        format!("{}/event?{}", self.endpoints.delivery, query.finish())
    }

    /// Replaces the macros in an address that is called along with the ad.
    pub fn expand_url(&self, ad: &Ad, placement: &Placement, url: &str) -> String {
        Values { renderer: self, ad, placement, log_url: "" }.resolve(url)
    }

    /// Replaces the macros in code that a player shows by itself. The player also counts the view,
    /// so `{logurl}` is empty. Revive counts such views twice.
    pub fn expand_html(&self, ad: &Ad, placement: &Placement, code: &str) -> String {
        Values { renderer: self, ad, placement, log_url: "" }.expand(code, Escaping::Html)
    }

    /// Where a click leads if its URL does not say so itself.
    pub fn destination(&self, ad: &Ad, placement: &Placement) -> Option<String> {
        Values { renderer: self, ad, placement, log_url: "" }.fill_in(&ad.click_url)
    }

    /// Beacon for a request that showed no ad.
    pub fn blank_beacon(&self, placement: &Placement) -> String {
        beacon(&self.log_url(0, placement), placement.random)
    }
}

/// Hidden image that counts an impression once the browser shows the ad.
fn beacon(log_url: &str, random: &str) -> String {
    format!(
        "<div id='beacon_{}' style='position: absolute; left: 0px; top: 0px; visibility: hidden;'>\
         <img src='{}' width='0' height='0' alt='' style='width: 0px; height: 0px;' /></div>",
        html(random),
        html(log_url),
    )
}

/// The impression counts once the frame has loaded the first time.
fn html5_frame(url: &str, ad: &Ad, count: bool) -> String {
    let script = if count {
        "<script>document.getElementById('h5-{random}').onload = function () { \
         this.onload = null; new Image().src = '{logurl}'; };</script>"
    } else {
        ""
    };
    format!(
        "<iframe id='h5-{{random}}' name='h5-{{random}}' src='{}?clickTag={{clickurl_enc}}' \
         sandbox='{sandbox}' width='{width}' height='{height}' scrolling='no' frameborder='0' \
         style='width: {width}px; height: {height}px; border: 0'></iframe>{script}",
        html(url),
        sandbox = SANDBOX.trim_start_matches("sandbox "),
        width = ad.width,
        height = ad.height,
    )
}

/// Characters that no part of a URL may contain as they are.
const OUTSIDE_OF_URLS: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'\'')
    .add(b'<')
    .add(b'>')
    .add(b'\\')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Escaping {
    Html,
    Url,
}

struct Values<'a> {
    renderer: &'a Renderer<'a>,
    ad: &'a Ad,
    placement: &'a Placement<'a>,
    log_url: &'a str,
}

impl Values<'_> {
    /// Replaces `{name}` macros. Names that mean nothing are left as they are, since they may be
    /// part of a script.
    fn expand(&self, code: &str, escaping: Escaping) -> String {
        let mut output = String::with_capacity(code.len() + 512);
        let mut rest = code;
        while let Some(start) = rest.find('{') {
            output.push_str(&rest[..start]);
            rest = &rest[start..];
            let name = rest[1..]
                .split_once('}')
                .map(|(name, _)| name)
                .filter(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
            let Some(name) = name.filter(|name| !name.is_empty()) else {
                output.push('{');
                rest = &rest[1..];
                continue;
            };
            let after = &rest[name.len() + 2..];
            if let Some(form) = name.strip_prefix("clickurl").and_then(UrlForm::from_suffix) {
                let custom =
                    (escaping == Escaping::Html).then(|| custom_destination(after)).flatten();
                let (url, used) = match custom {
                    Some((destination, used)) => (self.click_url(Some(&destination)), used),
                    None => (self.click_url(None), 0),
                };
                output.push_str(&form.encode(&url));
                rest = &after[used..];
                continue;
            }
            match self.value(name, escaping) {
                Some(value) => output.push_str(&value),
                None => output.push_str(&rest[..name.len() + 2]),
            }
            rest = after;
        }
        output.push_str(rest);
        output
    }

    fn value(&self, name: &str, escaping: Escaping) -> Option<String> {
        if let Some(form) = name.strip_prefix("logurl").and_then(UrlForm::from_suffix) {
            return Some(form.encode(self.log_url).into_owned());
        }
        let escape = |value: &str| match escaping {
            Escaping::Html => html(value).into_owned(),
            Escaping::Url => encode(value),
        };
        // Values of the page may be a whole path or address, so they keep what makes them one.
        // Whoever needs a single value of a query says so with `_enc`, as in Revive.
        let plain = |value: &str| match escaping {
            Escaping::Html => html(value).into_owned(),
            Escaping::Url => utf8_percent_encode(value, OUTSIDE_OF_URLS).to_string(),
        };
        let placement = self.placement;
        Some(match name {
            "timestamp" => placement.now.to_string(),
            "random" => escape(placement.random),
            "target" => escape(self.target()),
            "url_prefix" => self.renderer.endpoints.delivery.to_owned(),
            "img_url_prefix" => self.renderer.endpoints.files.to_owned(),
            "bannerid" => self.ad.id.to_string(),
            "zoneid" => placement.zone_id.to_string(),
            "source" => plain(placement.source),
            "pageurl" => encode(placement.page_url),
            "width" => self.ad.width.to_string(),
            "height" => self.ad.height.to_string(),
            "websiteid" => placement.website_id.to_string(),
            "campaignid" => self.ad.campaign_id.to_string(),
            "advertiserid" => self.ad.advertiser_id.to_string(),
            "referer" => escape(placement.referrer),
            "rel" => escape(placement.rel),
            _ => match name.strip_suffix("_enc").and_then(|name| placement.params.get(name)) {
                Some(value) => encode(value),
                None => plain(placement.params.get(name)?),
            },
        })
    }

    fn target(&self) -> &str {
        [self.placement.target, &self.ad.target]
            .into_iter()
            .find(|target| !target.is_empty())
            .unwrap_or("_blank")
    }

    /// Replaces the macros of a destination. It cannot contain the click URL that leads to it.
    fn resolve(&self, destination: &str) -> String {
        if destination.contains("{clickurl") {
            return destination.to_owned();
        }
        self.expand(destination, Escaping::Url)
    }

    /// Replaces the macros of a destination, if what the page asked for fills in the rest of the
    /// address and does not decide whose it is. Otherwise the server would lead anywhere, with its
    /// own signature. Revive puts no values of the page into destinations at all.
    fn fill_in(&self, destination: &str) -> Option<String> {
        let nothing = HashMap::new();
        let blank = Placement {
            source: "",
            page_url: "",
            referrer: "",
            params: &nothing,
            ..*self.placement
        };
        let fixed = Values { placement: &blank, ..*self }.resolve(destination);
        let url = self.resolve(destination);
        let owner = |address: &str| {
            let url = url::Url::parse(address).ok().filter(|url| !url.cannot_be_a_base())?;
            Some(url[..url::Position::BeforePath].to_owned())
        };
        (url == fixed || owner(&url).is_some_and(|it| Some(it) == owner(&fixed))).then_some(url)
    }

    /// URL that counts a click and redirects. It only carries a destination if the server could
    /// not look it up by itself: one given in the HTML, or one with macros. One that the page
    /// chose leads to that of the ad instead.
    fn click_url(&self, custom: Option<&str>) -> String {
        let placement = self.placement;
        let destination = match custom {
            Some(url) => self.fill_in(url),
            None if self.ad.click_url.contains('{') => self.fill_in(&self.ad.click_url),
            None => None,
        };
        let destination = destination.as_deref();
        let claim = Claim {
            purpose: Purpose::Click { destination },
            ad_id: self.ad.id,
            zone_id: placement.zone_id,
            issued_at: placement.now,
        };
        let mut query = form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("b", &self.ad.id.to_string())
            .append_pair("z", &placement.zone_id.to_string())
            .append_pair("t", &placement.now.to_string())
            .append_pair("s", &self.renderer.signer.sign(&claim));
        if !placement.source.is_empty() {
            query.append_pair("source", placement.source);
        }
        if !placement.log_clicks {
            query.append_pair("log", "no");
        }
        if let Some(destination) = destination {
            query.append_pair("u", destination);
        }
        let url = format!("{}/click?{}", self.renderer.endpoints.delivery, query.finish());
        if is_safe_prefix(placement.outer_click_url) {
            format!("{}{}", placement.outer_click_url, encode(&url))
        } else {
            url
        }
    }
}

/// Whether an address from the request may stand in front of ours. `{clickurl}` is written as it
/// is, so nothing in it may end an attribute or a string. `is_web_address` refuses control
/// characters already.
fn is_safe_prefix(url: &str) -> bool {
    let is_risky = |c: char| c.is_whitespace() || "'\"<>`\\".contains(c);
    is_web_address(url) && !url.contains(is_risky)
}

/// How a URL macro is written: as is, `_enc` for use in another URL, `_html` for an attribute.
#[derive(Debug, Clone, Copy)]
enum UrlForm {
    Plain,
    UrlEncoded,
    Html,
}

impl UrlForm {
    fn from_suffix(suffix: &str) -> Option<Self> {
        match suffix {
            "" => Some(Self::Plain),
            "_enc" => Some(Self::UrlEncoded),
            "_html" => Some(Self::Html),
            _ => None,
        }
    }

    fn encode(self, url: &str) -> Cow<'_, str> {
        match self {
            Self::Plain => Cow::Borrowed(url),
            Self::UrlEncoded => Cow::Owned(encode(url)),
            Self::Html => html(url),
        }
    }
}

/// Reads the destination in `{clickurl}https://example.com/`, up to the closing quote or a space.
/// Returns it decoded, with the length it has in the code.
fn custom_destination(code: &str) -> Option<(String, usize)> {
    let end = code.find(['\'', '"', ' '])?;
    let raw = &code[..end];
    let lower = raw.to_ascii_lowercase();
    let scheme = ["https:", "http:", "https%3a", "http%3a"]
        .into_iter()
        .find(|scheme| lower.starts_with(scheme))
        .unwrap_or("");
    let after_scheme = &lower[scheme.len()..];
    let encoded = if after_scheme.starts_with("//") {
        false
    } else if after_scheme.starts_with("%2f%2f") {
        true
    } else {
        return None;
    };
    let mut url = if encoded {
        form_urlencoded::parse(format!("u={raw}").as_bytes()).next()?.1.into_owned()
    } else {
        html_escape::decode_html_entities(raw).into_owned()
    };
    if scheme.is_empty() {
        url.insert_str(0, "https:");
    }
    is_web_address(&url).then_some((url, end))
}

fn html(value: &str) -> Cow<'_, str> {
    html_escape::encode_quoted_attribute(value)
}

fn encode(value: &str) -> String {
    form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use super::*;
    use crate::model::test_ad;

    /// One key for all signers of a run, so that what one signs another accepts.
    static KEY: LazyLock<[u8; 32]> = LazyLock::new(rand::random);

    fn signer() -> Signer {
        Signer::new(&*KEY)
    }

    const ENDPOINTS: Endpoints =
        Endpoints { delivery: "https://ads.example/d", files: "https://ads.example/files" };

    fn ad(creative: Creative) -> Ad {
        Ad { campaign_id: 6, alt: "It's \"new\"".into(), ..test_ad(5, creative) }
    }

    fn placement(params: &HashMap<String, String>) -> Placement<'_> {
        Placement {
            zone_id: 9,
            website_id: 3,
            source: "",
            page_url: "",
            referrer: "",
            target: "",
            outer_click_url: "",
            params,
            with_text: false,
            with_beacon: true,
            log_clicks: true,
            now: 1_800_000_000,
            random: "r4nd0m",
            rel: "noopener nofollow",
        }
    }

    fn render(ad: &Ad, placement: &Placement) -> Rendered {
        let signer = signer();
        Renderer { endpoints: ENDPOINTS, signer: &signer }.render(ad, placement, "", "")
    }

    fn html_of(code: &str, placement: &Placement) -> String {
        let without_beacon = Placement { with_beacon: false, ..*placement };
        render(&ad(Creative::Html(code.into())), &without_beacon).html
    }

    fn query(url: &str) -> HashMap<String, String> {
        url::Url::parse(url).unwrap().query_pairs().into_owned().collect()
    }

    #[test]
    fn images_are_linked_escaped_and_counted_once() {
        let params = HashMap::new();
        let image = ad(Creative::Image(ImageSource::File("ab/cd.png".into())));
        let result = render(&image, &placement(&params));
        assert!(result.html.starts_with("<a href='https://ads.example/d/click?b=5&amp;z=9"));
        assert!(result.html.contains("target='_blank' rel='noopener nofollow'"));
        assert!(result.html.contains("src='https://ads.example/files/ab/cd.png' width='468'"));
        assert!(!result.html.contains("It's"), "the alt text must not close the attribute");
        assert_eq!(result.html.matches("/d/view?").count(), 1);
    }

    #[test]
    fn the_text_of_an_image_ad_is_shown_below_it_when_asked() {
        let params = HashMap::new();
        let mut image = ad(Creative::Image(ImageSource::Url("https://cdn.example/a.png".into())));
        image.body = "Buy <now>".into();
        let quiet = Placement { with_beacon: false, ..placement(&params) };
        let with_text = Placement { with_text: true, ..quiet };
        let result = render(&image, &with_text);
        let link = format!(
            "<a href='{}' target='_blank' rel='noopener nofollow'>",
            html(&result.click_url)
        );
        let alt = html(&image.alt);
        assert_eq!(
            result.html,
            format!(
                "{link}<img src='https://cdn.example/a.png' width='468' height='60' alt='{alt}' \
                 title='{alt}' border='0' /></a><br />{link}Buy &lt;now&gt;</a>"
            )
        );
        assert!(!render(&image, &quiet).html.contains("<br />"), "only when asked");
        image.body.clear();
        assert!(!render(&image, &with_text).html.contains("<br />"), "nothing to show");
    }

    #[test]
    fn destinations_that_refer_to_the_click_url_are_left_alone() {
        let params = HashMap::new();
        let signer = signer();
        let renderer = Renderer { endpoints: ENDPOINTS, signer: &signer };
        let mut text = ad(Creative::Text);
        text.click_url = "https://shop.example/?z={zoneid}&back={clickurl_enc}".into();
        let destination = renderer.destination(&text, &placement(&params));
        let left_alone = "https://shop.example/?z={zoneid}&back={clickurl_enc}";
        assert_eq!(destination.as_deref(), Some(left_alone));
    }

    #[test]
    fn unknown_forms_of_url_macros_stay_untouched() {
        let params = HashMap::new();
        let code = "{clickurl_raw} {logurl_js}";
        assert_eq!(html_of(code, &placement(&params)), code);
    }

    #[test]
    fn destinations_in_html_without_a_scheme_use_https() {
        let params = HashMap::new();
        let destination = |code: &str| {
            let output = html_of(code, &placement(&params));
            let url = output.strip_prefix("<a href='").unwrap().strip_suffix("'>").unwrap();
            query(&html_escape::decode_html_entities(url))["u"].clone()
        };
        assert_eq!(
            destination("<a href='{clickurl}//other.example/a'>"),
            "https://other.example/a"
        );
        assert_eq!(
            destination("<a href='{clickurl}%2F%2Fother.example%2Fb'>"),
            "https://other.example/b"
        );
    }

    #[test]
    fn players_and_empty_tags_get_signed_addresses() {
        let params = HashMap::new();
        let signer = signer();
        let renderer = Renderer { endpoints: ENDPOINTS, signer: &signer };
        let place = Placement { log_clicks: false, ..placement(&params) };
        let claim = |purpose| Claim { purpose, ad_id: 5, zone_id: 9, issued_at: 1_800_000_000 };

        let event = renderer.event_url(5, "midpoint", &place);
        assert!(
            event.starts_with("https://ads.example/d/event?e=midpoint&b=5&z=9&t=1800000000&s=")
        );
        let signature = &query(&event)["s"];
        let video = claim(Purpose::Video { event: "midpoint" });
        assert!(signer.verify(&video, signature, 0, 1_800_000_000));

        let destination = Some("https://other.example/");
        let click = query(&renderer.click_url(&ad(Creative::Text), &place, destination));
        assert_eq!((click["log"].as_str(), click["u"].as_str()), ("no", "https://other.example/"));
        let click_claim = claim(Purpose::Click { destination });
        assert!(signer.verify(&click_claim, &click["s"], 0, 1_800_000_000));

        let blank = renderer.blank_beacon(&place);
        assert_eq!(blank, beacon(&renderer.log_url(0, &place), "r4nd0m"));
        assert!(blank.contains("/d/view?b=0&amp;z=9"));
    }

    #[test]
    fn videos_render_nothing_and_html5_counts_only_with_a_beacon() {
        let params = HashMap::new();
        let quiet = Placement { with_beacon: false, ..placement(&params) };
        let video = Creative::Video {
            video: Box::default(),
            video_file: String::new(),
            file: String::new(),
            html: String::new(),
        };
        assert_eq!(render(&ad(video), &quiet).html, "");
        let html5 = render(&ad(Creative::Html5("dir".into())), &quiet).html;
        assert!(html5.starts_with("<iframe id='h5-r4nd0m'"), "{html5}");
        assert!(html5.ends_with("</iframe>"), "{html5}");
    }

    #[test]
    fn values_in_destinations_are_encoded() {
        let params = HashMap::new();
        let signer = signer();
        let renderer = Renderer { endpoints: ENDPOINTS, signer: &signer };
        let place =
            Placement { target: "_top", referrer: "https://a.example/?b=c", ..placement(&params) };
        let url = "https://x.example/?t={target}&r={referer}&n={random}";
        assert_eq!(
            renderer.expand_url(&ad(Creative::Text), &place, url),
            "https://x.example/?t=_top&r=https%3A%2F%2Fa.example%2F%3Fb%3Dc&n=r4nd0m"
        );
    }

    #[test]
    fn ads_without_a_destination_are_not_linked() {
        let params = HashMap::new();
        let mut text = ad(Creative::Text);
        text.click_url.clear();
        text.body = "Hello".into();
        let quiet = Placement { with_beacon: false, ..placement(&params) };
        assert_eq!(render(&text, &quiet).html, "Hello");
    }

    #[test]
    fn html_that_counts_itself_gets_no_beacon() {
        let params = HashMap::new();
        let own = ad(Creative::Html("<img src='{logurl_html}'>".into()));
        let result = render(&own, &placement(&params));
        assert_eq!(result.html.matches("/d/view?").count(), 1);
        assert!(!result.html.contains("beacon_"));

        let plain = ad(Creative::Html("<b>x</b>".into()));
        assert_eq!(render(&plain, &placement(&params)).html.matches("/d/view?").count(), 1);

        let html5 = ad(Creative::Html5("dir".into()));
        let html5 = render(&html5, &placement(&params)).html;
        assert_eq!(html5.matches("/d/view?").count(), 1);
        // A frame loads again when its ad goes to another page or the page moves it.
        assert!(
            html5.contains("onload = function () { this.onload = null; new Image()"),
            "{html5}"
        );
    }

    #[test]
    fn request_values_are_escaped_and_never_expanded_again() {
        let params = HashMap::from([
            ("name".to_owned(), "<script>'{bannerid}'".to_owned()),
            ("q".to_owned(), "a b&c".to_owned()),
        ]);
        let hostile = Placement {
            source: "\"><script>",
            referrer: "https://x/'onload='",
            ..placement(&params)
        };
        assert_eq!(html_of("{name}", &hostile), html("<script>'{bannerid}'"));
        assert_eq!(html_of("{q_enc}", &hostile), "a+b%26c");
        for macro_name in ["{source}", "{referer}"] {
            let output = html_of(macro_name, &hostile);
            assert!(!output.contains(['<', '"', '\'']), "{macro_name}: {output}");
        }
    }

    #[test]
    fn unknown_names_and_script_code_stay_untouched() {
        let params = HashMap::new();
        let code = "function f() { return {a: 1}; } {unknown} {} {";
        assert_eq!(html_of(code, &placement(&params)), code);
        assert_eq!(html_of("{bannerid}/{campaignid}/{zoneid}", &placement(&params)), "5/6/9");
    }

    #[test]
    fn every_macro_has_its_value() {
        let params = HashMap::new();
        let page = Placement {
            source: "news",
            page_url: "https://site.example/?a=b",
            referrer: "https://search.example/",
            ..placement(&params)
        };
        let ad = ad(Creative::Text);
        let values = [
            ("{timestamp}", "1800000000".to_owned()),
            ("{random}", "r4nd0m".to_owned()),
            ("{target}", "_blank".to_owned()),
            ("{url_prefix}", ENDPOINTS.delivery.to_owned()),
            ("{img_url_prefix}", ENDPOINTS.files.to_owned()),
            ("{source}", "news".to_owned()),
            ("{pageurl}", "https%3A%2F%2Fsite.example%2F%3Fa%3Db".to_owned()),
            ("{referer}", html("https://search.example/").into_owned()),
            ("{width}x{height}", format!("{}x{}", ad.width, ad.height)),
            ("{websiteid}", "3".to_owned()),
            ("{advertiserid}", ad.advertiser_id.to_string()),
            ("{rel}", "noopener nofollow".to_owned()),
        ];
        for (name, value) in values {
            assert_eq!(html_of(name, &page), value, "{name}");
        }
    }

    #[test]
    fn click_urls_are_signed_for_their_destination() {
        let signer = signer();
        let params = HashMap::new();
        let check = |url: &str, destination: Option<&str>| {
            let query = query(url);
            assert_eq!(query.get("u").map(String::as_str), destination);
            let claim = Claim {
                purpose: Purpose::Click { destination },
                ad_id: 5,
                zone_id: 9,
                issued_at: 1_800_000_000,
            };
            assert!(signer.verify(&claim, &query["s"], 0, 1_800_000_000));
        };
        check(&render(&ad(Creative::Text), &placement(&params)).click_url, None);

        let custom =
            html_of("<a href='{clickurl}https://other.example/?a=1&b=2'>", &placement(&params));
        let url = custom.strip_prefix("<a href='").unwrap().strip_suffix("'>").unwrap();
        check(url, Some("https://other.example/?a=1&b=2"));

        let encoded =
            html_of("\"{clickurl_enc}https%3A%2F%2Fother.example%2F\"", &placement(&params));
        let url = query(&format!("http://x/?v={}", encoded.trim_matches('"')))["v"].clone();
        check(&url, Some("https://other.example/"));
    }

    #[test]
    fn destinations_with_macros_are_resolved() {
        let params = HashMap::from([
            ("category".to_owned(), "men/größe 5".to_owned()),
            ("landing".to_owned(), "https://shop.example/a?b=c&d=e".to_owned()),
        ]);
        let resolve = |destination: &str| {
            let mut text = ad(Creative::Text);
            text.click_url = destination.into();
            let from = Placement { source: "a/b", page_url: "https://a.b/c", ..placement(&params) };
            query(&render(&text, &from).click_url)["u"].clone()
        };
        // Values can be part of the path, or a whole address.
        assert_eq!(
            resolve("https://shop.example/{category}/?from={source}&zone={zoneid}"),
            "https://shop.example/men/gr%C3%B6%C3%9Fe%205/?from=a/b&zone=9"
        );
        // In a query they are encoded if they say so. The page always is.
        assert_eq!(
            resolve("https://shop.example/?c={category_enc}&l={landing_enc}&p={pageurl}"),
            "https://shop.example/?c=men%2Fgr%C3%B6%C3%9Fe+5&l=https%3A%2F%2Fshop.example%2Fa%3Fb%3Dc%26d%3De\
             &p=https%3A%2F%2Fa.b%2Fc"
        );
    }

    #[test]
    fn values_of_the_page_fill_in_destinations_but_do_not_choose_their_owner() {
        let params = HashMap::from([
            ("landing".to_owned(), "https://evil.example/".to_owned()),
            ("host".to_owned(), "evil.example".to_owned()),
            ("path".to_owned(), "shoes".to_owned()),
        ]);
        let signed = |click_url: &str, code: &str| {
            let mut banner = ad(Creative::Html(code.into()));
            banner.click_url = click_url.into();
            let html = render(&banner, &placement(&params)).html;
            let url = html.split(['\'', '"']).find(|part| part.contains("/click?")).unwrap();
            query(&html_escape::decode_html_entities(url)).get("u").cloned()
        };
        let link = "<a href='{clickurl}'>";
        let own = signed("https://shop.example/{path}/", link);
        assert_eq!(own.as_deref(), Some("https://shop.example/shoes/"));
        assert_eq!(signed("{landing}", link), None, "the page decides the address");
        assert_eq!(signed("https://{host}/", link), None, "the page decides the host");
        let link = "<a href='{clickurl}{landing}'>";
        assert_eq!(signed("https://shop.example/", link), None, "the ad's own destination");
        let link = "<a href='{clickurl}https://other.example/{path}'>";
        assert_eq!(signed("", link).as_deref(), Some("https://other.example/shoes"));

        let signer = signer();
        let renderer = Renderer { endpoints: ENDPOINTS, signer: &signer };
        let mut text = ad(Creative::Text);
        text.click_url = "{landing}".into();
        assert_eq!(renderer.destination(&text, &placement(&params)), None);
        text.click_url = "https://shop.example/{path}".into();
        let destination = renderer.destination(&text, &placement(&params));
        assert_eq!(destination.as_deref(), Some("https://shop.example/shoes"));
    }

    #[test]
    fn values_of_the_page_cannot_leave_an_address() {
        let hostile = "x'\"><script>\r\n{zoneid} \\";
        let params = HashMap::from([("v".to_owned(), hostile.to_owned())]);
        let signer = signer();
        let renderer = Renderer { endpoints: ENDPOINTS, signer: &signer };
        let text = ad(Creative::Text);
        let url = renderer.expand_url(&text, &placement(&params), "https://x.example/{v}");
        assert_eq!(url, "https://x.example/x%27%22%3E%3Cscript%3E%0D%0A%7Bzoneid%7D%20%5C");
    }

    #[test]
    fn code_of_players_has_its_macros_replaced() {
        let params = HashMap::from([("topic".to_owned(), "<b>".to_owned())]);
        let signer = signer();
        let renderer = Renderer { endpoints: ENDPOINTS, signer: &signer };
        let mut video = ad(Creative::Text);
        video.click_url = "https://shop.example/".into();
        let code = "<a href='{clickurl_html}'>{topic}</a><img src='{logurl_html}'>";
        let html = renderer.expand_html(&video, &placement(&params), code);
        let expected = "<a href='https://ads.example/d/click?b=5&amp;z=9&amp;t=1800000000&amp;s=";
        assert!(html.starts_with(expected), "{html}");
        assert!(html.ends_with("'>&lt;b&gt;</a><img src=''>"), "{html}");
    }

    #[test]
    fn tracked_links_in_html_keep_their_macros() {
        let params = HashMap::new();
        let code = crate::html::track_clicks("<a href='https://x.example/?z={zoneid}'>", "", true);
        let output = html_of(&code, &placement(&params));
        let url = output.strip_prefix("<a href='").unwrap().split('\'').next().unwrap();
        assert_eq!(query(&html_escape::decode_html_entities(url))["u"], "https://x.example/?z=9");
        assert!(output.contains("target='_blank'"));
    }

    #[test]
    fn outer_click_trackers_must_be_web_addresses() {
        let params = HashMap::new();
        let click = |outer: &str| {
            let outer = Placement { outer_click_url: outer, ..placement(&params) };
            render(&ad(Creative::Text), &outer).click_url
        };
        assert!(click("https://outer.example/c?u=").starts_with(
            "https://outer.example/c?u=https%3A%2F%2Fads.example%2Fd%2Fclick%3Fb%3D5"
        ));
        assert!(click("javascript:alert(1)//").starts_with("https://ads.example/d/click?"));
        // `{clickurl}` is written as it is, so nothing in it may end an attribute.
        for end in ["'", "\"", "<", ">", "`", "\\", " ", "\n", "\u{a0}", "\0", "\u{7f}"] {
            let hostile = format!("https://outer.example/{end}onload=alert(1)");
            assert!(click(&hostile).starts_with("https://ads.example/d/click?"), "{hostile}");
        }
    }
}
