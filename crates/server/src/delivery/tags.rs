//! The addresses that tags load ads from.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use axum::Json;
use axum::extract::State;
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_ORIGIN, CACHE_CONTROL,
    CONTENT_SECURITY_POLICY, CONTENT_TYPE, LOCATION, VARY,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use reoxide_core::deliver::Wanted;
use reoxide_core::model::ZoneKind;
use reoxide_core::request::Part;
use serde_json::{Map, json};
use sha2::{Digest, Sha256};
use url::form_urlencoded;

use super::serve::{Served, Server, image_address, requested};
use super::track::pixel;
use super::visitor::Visitor;
use crate::app::App;

const MAX_ZONES: usize = 100;
pub const JAVASCRIPT: HeaderValue = HeaderValue::from_static("text/javascript; charset=utf-8");
pub const SANDBOX: HeaderValue = HeaderValue::from_static(reoxide_core::render::SANDBOX);
/// The admin's preview of a banner, whose links open a window of their own. Nothing in it may
/// replace the admin around it.
pub const PREVIEW_SANDBOX: HeaderValue = HeaderValue::from_static(
    "sandbox allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox",
);
pub const HTML: HeaderValue = HeaderValue::from_static("text/html; charset=utf-8");

/// Short id of this ad server, so that tags of several servers can share a page.
pub fn tag_id(app: &App) -> String {
    let digest = Sha256::digest(app.options.delivery_url.as_bytes());
    digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect()
}

/// A string that is safe inside a script, even one that is part of an HTML page.
pub fn js_string(value: &str) -> String {
    let literal = serde_json::to_string(value).expect("a string");
    literal
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// The scripts are minified once. Their placeholders are names and strings, which the minifier
/// leaves as they are.
static ASYNC_JS: LazyLock<String> = LazyLock::new(|| minify(include_str!("../../assets/async.js")));
static PAGE_JS: LazyLock<String> = LazyLock::new(|| minify(include_str!("../../assets/page.js")));

/// Falls back to the readable script if the minifier does not understand it.
pub fn minify(script: &str) -> String {
    match minifier::js::minify(script) {
        Ok(minified) => minified.to_string(),
        Err(error) => {
            tracing::error!(error, "script is not minified");
            script.to_owned()
        }
    }
}

pub fn no_store(content_type: HeaderValue) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, content_type);
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    headers
}

/// The script behind asynchronous tags.
pub async fn async_script(State(app): State<Arc<App>>) -> Response {
    let script = ASYNC_JS
        .replace("__ID__", &tag_id(&app))
        .replace("__URL__", &format!("{}/d/async.json", app.options.delivery_url));
    let cache = HeaderValue::from_static("public, max-age=3600");
    ([(CONTENT_TYPE, JAVASCRIPT), (CACHE_CONTROL, cache)], script).into_response()
}

/// The zones of a page, in one request.
pub async fn async_ads(State(app): State<Arc<App>>, mut visitor: Visitor) -> Response {
    let prefix = visitor.param("prefix").to_owned();
    let is_name = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
    if !prefix.bytes().all(is_name) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let zones = visitor.param("zones").to_owned();
    let origin = visitor.origin.clone();
    let mut server = Server::new(&app, &mut visitor);
    let mut ads = Map::new();
    let zones = zones.split('|').enumerate().filter(|(_, zone)| !zone.is_empty()).take(MAX_ZONES);
    for (position, zone) in zones {
        let Ok(zone) = zone.parse() else { continue };
        let served = server.serve(&[Part::Zone(zone)]);
        let (width, height) = served.size();
        let entry = json!({
            "html": served.html,
            "width": width,
            "height": height,
            "iframeFriendly": served.ad.as_deref().is_some_and(|ad| ad.iframe_friendly),
        });
        ads.insert(format!("{prefix}{position}"), entry);
    }
    let mut headers = no_store(HeaderValue::from_static("application/json"));
    server.finish(&mut headers).await;
    allow_origin(origin, &mut headers);
    (headers, Json(ads)).into_response()
}

/// Lets scripts of any website read the answer, with the cookies of the viewer.
pub fn allow_origin(origin: Option<HeaderValue>, headers: &mut HeaderMap) {
    if let Some(origin) = origin.filter(|origin| origin.as_bytes().starts_with(b"http")) {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
    }
    headers.insert(VARY, HeaderValue::from_static("Origin"));
}

/// Script that writes a single ad into the page while it loads.
pub async fn script(State(app): State<Arc<App>>, mut visitor: Visitor) -> Response {
    let parts = requested(&visitor);
    let mut server = Server::new(&app, &mut visitor);
    let served = server.serve(&parts);
    let page = server.page.encode();
    let mut headers = no_store(JAVASCRIPT);
    server.finish(&mut headers).await;
    let mut script = String::new();
    if !page.is_empty() {
        script = format!("window.reoxidePage={};\n", js_string(&page));
    }
    if !served.html.is_empty() {
        script.push_str(&format!("document.write({});\n", js_string(&served.html)));
    }
    (headers, script).into_response()
}

/// Page with a single ad, for an `<iframe>`.
pub async fn frame(State(app): State<Arc<App>>, mut visitor: Visitor) -> Response {
    let parts = requested(&visitor);
    let refresh = visitor.id("refresh").filter(|seconds| *seconds > 0);
    let image_name = image_name(&visitor);
    let rewrite = visitor.param("rewrite") != "0";
    let resize = visitor.flag("resize");
    let mut server = Server::new(&app, &mut visitor);
    server.own_page = true;
    let served = server.serve(&parts);
    let mut headers = no_store(HTML);
    server.finish(&mut headers).await;
    remember_image(&app, &visitor, &served, image_name.as_deref(), &mut headers);
    sandbox(&app, &mut headers);

    let html = if rewrite { retarget(&served.html) } else { served.html.clone() };
    let ad = served.ad.as_deref();
    let title = ad.map(|ad| ad.alt.as_str()).filter(|alt| !alt.is_empty());
    let mut head = String::new();
    if let Some(seconds) = refresh {
        head.push_str(&format!(
            "<meta http-equiv=\"refresh\" content=\"{seconds};url={}\">",
            html_escape::encode_double_quoted_attribute(&own_address(&visitor))
        ));
    }
    if let Some(ad) = ad.filter(|ad| resize && ad.width > 0 && ad.height > 0) {
        // Only works for pages on the host of the ad server.
        head.push_str(&format!(
            "<script>try{{var f=window.frameElement;f.width={};f.height={}}}catch(e){{}}</script>",
            ad.width, ad.height
        ));
    }
    (headers, document(title.unwrap_or("Advertisement"), &head, &html)).into_response()
}

/// The address of a frame, relative to itself, with the page it is on. Once a frame has loaded
/// itself again, its browser names the frame as the page it comes from.
fn own_address(visitor: &Visitor) -> String {
    let mut params: BTreeMap<&str, &str> =
        visitor.params.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    params.entry("loc").or_insert(&visitor.page_url);
    format!("?{}", form_urlencoded::Serializer::new(String::new()).extend_pairs(params).finish())
}

pub fn document(title: &str, head: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{}</title>{head}\
         <style>body{{margin:0;background:transparent;text-align:center}}</style></head>\
         <body>{body}</body></html>",
        html_escape::encode_text(title)
    )
}

/// Ad code may contain anything. If it is served from the host of the admin, it must not be able
/// to use the session there.
pub fn sandbox(app: &App, headers: &mut HeaderMap) {
    if app.options.shares_host() {
        headers.insert(CONTENT_SECURITY_POLICY, SANDBOX);
    }
}

/// Links meant for the page around the frame have to go one level up.
fn retarget(html: &str) -> String {
    html.replace("target='_parent'", "target='_top'")
        .replace("target=\"_parent\"", "target=\"_top\"")
        .replace("target='_self'", "target='_parent'")
        .replace("target=\"_self\"", "target=\"_parent\"")
}

/// An image for pages without scripts. Its link is a separate address, so a cookie remembers
/// which ad was shown under the name the tag gives it.
pub async fn image(State(app): State<Arc<App>>, mut visitor: Visitor) -> Response {
    let parts = requested(&visitor);
    let name = image_name(&visitor).unwrap_or_else(|| "default".into());
    let mut server = Server::new(&app, &mut visitor);
    server.wanted = Wanted::Image;
    let served = server.serve(&parts);
    let mut headers = no_store(HTML);
    server.finish(&mut headers).await;
    remember_image(&app, &visitor, &served, Some(&name), &mut headers);

    let address = image_address(&app, served.ad.as_deref());
    let address = address.or(served.fallback_image).and_then(|url| super::track::location(&url));
    let Some(address) = address else { return pixel(headers) };
    headers.remove(CONTENT_TYPE);
    headers.insert(LOCATION, address);
    (StatusCode::FOUND, headers).into_response()
}

fn image_name(visitor: &Visitor) -> Option<String> {
    let name = visitor.param("n");
    let is_valid = !name.is_empty()
        && name.len() <= 32
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric());
    is_valid.then(|| name.to_owned())
}

fn remember_image(
    app: &App,
    visitor: &Visitor,
    served: &Served,
    name: Option<&str>,
    headers: &mut HeaderMap,
) {
    if let (Some(name), Some(ad)) = (name, &served.ad) {
        let zone_id = served.zone.as_ref().map_or(0, |zone| zone.id);
        super::serve::cookie_writer(app, visitor, headers).image(name, ad.id, zone_id);
    }
}

/// All zones of a page as script variables, for pages that place them themselves.
pub async fn page_ads(State(app): State<Arc<App>>, mut visitor: Visitor) -> Response {
    let zones = visitor.param("zones").to_owned();
    let mut server = Server::new(&app, &mut visitor);
    let mut script = String::from("window.reoxideOutput={};\n");
    for zone in zones.split('|').filter(|zone| !zone.is_empty()).take(MAX_ZONES) {
        let (name, id) = zone.rsplit_once('=').unwrap_or((zone, zone));
        let Ok(id) = id.parse() else { continue };
        let served = server.serve(&[Part::Zone(id)]);
        let (name, html) = (js_string(name), js_string(&served.html));
        script.push_str(&format!("window.reoxideOutput[{name}]={html};\n"));
    }
    let mut headers = no_store(JAVASCRIPT);
    server.finish(&mut headers).await;
    (headers, script).into_response()
}

/// Loads all zones of a website at once. Pages may name the zones they need in `reoxideZones`.
pub async fn page_script(State(app): State<Arc<App>>, visitor: Visitor) -> Response {
    let website = visitor.id("id").unwrap_or(0);
    let zones = visitor.snapshot.websites.get(&website).map_or(&[][..], Vec::as_slice);
    // Popups open a window of their own and emails are not web pages.
    let zones = zones.iter().filter(|(_, _, kind)| {
        matches!(kind, ZoneKind::Banner | ZoneKind::Interstitial | ZoneKind::Text)
    });
    let ids: Map<String, serde_json::Value> =
        zones.map(|(id, _, _)| (id.to_string(), json!(id))).collect();
    // Whatever else the tag says is for every zone: values for rules, `block`, `target`...
    let extra: Vec<String> = visitor
        .params
        .iter()
        .filter(|(name, _)| *name != "id")
        .map(|(name, value)| format!("[{},{}]", js_string(name), js_string(value)))
        .collect();
    // What anybody can write into the address is added last, so nothing is replaced in it.
    let script = PAGE_JS
        .replace("__ZONES__", &serde_json::to_string(&ids).expect("plain data"))
        .replace("__URL__", &format!("{}/d", app.options.delivery_url))
        .replace("__EXTRA__", &format!("[{}]", extra.join(",")));
    let cache = HeaderValue::from_static("public, max-age=300");
    ([(CONTENT_TYPE, JAVASCRIPT), (CACHE_CONTROL, cache)], script).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_cannot_leave_a_script() {
        let hostile = "</script><script>alert(1)</script>\u{2028}\"'\\\n";
        let literal = js_string(hostile);
        assert!(!literal.contains(['<', '>', '\n', '\u{2028}']));
        assert_eq!(serde_json::from_str::<String>(&literal).unwrap(), hostile);
    }

    #[test]
    fn scripts_minified_once_are_the_same_as_ever() {
        let fill = |script: &str| {
            script
                .replace("__ID__", "a1b2")
                .replace("__URL__", "https://ads.example/d")
                .replace("__ZONES__", r#"{"5":5,"7":7}"#)
        };
        for (template, once) in [
            (include_str!("../../assets/async.js"), &ASYNC_JS),
            (include_str!("../../assets/page.js"), &PAGE_JS),
        ] {
            assert_eq!(fill(once), minify(&fill(template)));
            assert!(once.len() < template.len(), "minified");
        }
    }

    #[test]
    fn scripts_the_minifier_cannot_read_stay_as_they_are() {
        // The minifier gives up on template strings nested more than a thousand times.
        let nested = format!("var  a = {}1{};", "`${".repeat(1100), "}`".repeat(1100));
        assert_eq!(minify(&nested), nested, "the spaces stay");
        assert_eq!(minify("var  a = 1;"), "var a=1;");
    }

    #[test]
    fn links_in_frames_lead_out_of_the_frame() {
        assert_eq!(
            retarget("<a target='_parent'></a><a target=\"_self\"></a><a target='_blank'></a>"),
            "<a target='_top'></a><a target=\"_parent\"></a><a target='_blank'></a>"
        );
    }
}
