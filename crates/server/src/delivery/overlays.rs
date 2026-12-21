//! Ads that appear above a page: in a window of their own, or in a layer.

use std::sync::{Arc, LazyLock};

use axum::extract::State;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use reoxide_core::deliver::Wanted;
use serde_json::{Value, json};
use url::form_urlencoded;

use super::serve::{Server, requested};
use super::tags::{HTML, JAVASCRIPT, document, js_string, minify, no_store, sandbox};
use super::visitor::Visitor;
use crate::app::App;

/// JSON that is safe inside a script.
fn script_value(value: &Value) -> String {
    value
        .to_string()
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

static POPUP_JS: LazyLock<String> = LazyLock::new(|| minify(include_str!("../../assets/popup.js")));
static LAYER_JS: LazyLock<String> = LazyLock::new(|| minify(include_str!("../../assets/layer.js")));

/// Script that calls a function expression, minified once, with the given values.
fn call(function: &str, arguments: &[Value]) -> String {
    let arguments: Vec<String> = arguments.iter().map(script_value).collect();
    format!("{}({});", function.trim_end().trim_end_matches(';'), arguments.join(","))
}

fn number(visitor: &Visitor, name: &str, default: i64) -> i64 {
    visitor.param(name).trim().parse().unwrap_or(default)
}

/// A distance from the left or top, from the right or bottom if negative, or `center`.
fn position(visitor: &Visitor, name: &str) -> Value {
    match visitor.param(name) {
        "center" => json!("center"),
        value => value.trim().parse::<i64>().map_or(Value::Null, |value| json!(value)),
    }
}

/// Parameters that choose an ad and its window. The window itself has no use for them.
const POPUP_PARAMS: &[&str] = &[
    "zoneid",
    "bannerid",
    "campaignid",
    "what",
    "block",
    "blockcampaign",
    "context",
    "loc",
    "left",
    "top",
    "delay",
    "toolbars",
    "location",
    "menubar",
    "status",
    "resizable",
    "scrollbars",
];

/// Opens a window with an ad, if there is one.
pub async fn popup_script(State(app): State<Arc<App>>, mut visitor: Visitor) -> Response {
    let parts = requested(&visitor);
    let delay = match visitor.param("delay") {
        "exit" => json!("exit"),
        seconds => json!(seconds.trim().parse::<u32>().unwrap_or(0)),
    };
    let mut server = Server::new(&app, &mut visitor);
    server.own_page = true;
    let served = server.serve(&parts);
    let mut headers = no_store(JAVASCRIPT);
    server.finish(&mut headers).await;
    let Some(ad) = &served.ad else { return (headers, String::new()).into_response() };

    let mut query = form_urlencoded::Serializer::new(String::new());
    query
        .append_pair("bannerid", &ad.id.to_string())
        .append_pair("zoneid", &served.zone.as_ref().map_or(0, |zone| zone.id).to_string());
    // Everything else the page says may be a value that the ad shows.
    let mut others: Vec<_> =
        visitor.params.iter().filter(|(name, _)| !POPUP_PARAMS.contains(&name.as_str())).collect();
    others.sort();
    query.extend_pairs(others);
    query.append_pair("loc", &visitor.page_url);
    let url = format!("{}/d/popup?{}", app.options.delivery_url, query.finish());
    let (width, height) = served.size();
    let options = json!({
        "width": width,
        "height": height,
        "left": position(&visitor, "left"),
        "top": position(&visitor, "top"),
        "delay": delay,
        "toolbar": visitor.flag("toolbars"),
        "location": visitor.flag("location"),
        "menubar": visitor.flag("menubar"),
        "status": visitor.flag("status"),
        "resizable": visitor.flag("resizable"),
        "scrollbars": visitor.flag("scrollbars"),
    });
    let script = call(&POPUP_JS, &[json!(url), options]);
    (headers, script).into_response()
}

/// Content of that window.
pub async fn popup(State(app): State<Arc<App>>, mut visitor: Visitor) -> Response {
    let snapshot = visitor.snapshot.clone();
    let ad = visitor.id("bannerid").and_then(|id| snapshot.catalog.ads.get(&id));
    let Some(ad) = ad.filter(|ad| ad.active) else { return StatusCode::NOT_FOUND.into_response() };
    // The window counts for both, so they have to belong together.
    let zone = match visitor.id("zoneid").filter(|id| *id != 0) {
        Some(id) => {
            let zone = snapshot.catalog.zones.get(&id);
            let zone = zone.filter(|zone| zone.pool.iter().any(|entry| entry.ad.id == ad.id));
            let Some(zone) = zone else { return StatusCode::NOT_FOUND.into_response() };
            Some(zone)
        }
        None => None,
    };
    let timeout = number(&visitor, "timeout", 0);
    let server = Server::new(&app, &mut visitor);
    let rendered = server.render(ad, zone.map(AsRef::as_ref), &ad.prepend, &ad.append);
    let mut headers = no_store(HTML);
    server.finish(&mut headers).await;
    sandbox(&app, &mut headers);
    let head = if timeout > 0 {
        format!("<script>setTimeout(function(){{close()}},{})</script>", timeout.min(86_400) * 1000)
    } else {
        String::new()
    };
    let title = Some(ad.alt.as_str()).filter(|alt| !alt.is_empty()).unwrap_or("Advertisement");
    (headers, document(title, &head, &rendered.html)).into_response()
}

/// Shows an ad in a layer above the page. The styles are Revive's, whose `geocities` is called
/// `window` here.
pub async fn layer_script(State(app): State<Arc<App>>, mut visitor: Visitor) -> Response {
    let parts = requested(&visitor);
    let mut server = Server::new(&app, &mut visitor);
    server.wanted = Wanted::Page;
    let served = server.serve(&parts);
    let page = server.page.encode();
    let mut headers = no_store(JAVASCRIPT);
    server.finish(&mut headers).await;
    let mut script = String::new();
    if !page.is_empty() {
        script = format!("window.reoxidePage={};\n", js_string(&page));
    }
    let Some(ad) = &served.ad else {
        // Without an ad there is nothing to put into a layer, but the request still counts.
        if !served.html.is_empty() {
            script.push_str(&format!("document.write({});", js_string(&served.html)));
        }
        return (headers, script).into_response();
    };

    let color = |name: &str, default: &str| {
        let color = visitor.param(name).trim_start_matches('#');
        let is_color = matches!(color.len(), 3 | 6) && color.bytes().all(|b| b.is_ascii_hexdigit());
        format!("#{}", if is_color { color } else { default })
    };
    let word = |name: &str, allowed: &[&str]| {
        let found = allowed.iter().find(|word| **word == visitor.param(name));
        (*found.unwrap_or(&allowed[0])).to_owned()
    };
    let margin = |name: &str| match number(&visitor, name, 0) {
        0 => Value::Null,
        margin => json!(margin),
    };
    let style = word("layerstyle", &["window", "simple", "floater", "cursor"]);
    let transparent = matches!(visitor.param("transparent"), "" | "t" | "1");
    let (width, height) = served.size();
    let options = json!({
        "style": style,
        "width": width,
        "height": height,
        "align": word("align", &["right", "left", "center"]),
        "valign": word("valign", &["top", "middle", "bottom"]),
        "padding": number(&visitor, "padding", 2).clamp(0, 200),
        "shiftX": number(&visitor, "shifth", 0),
        "shiftY": number(&visitor, "shiftv", 0),
        "closeAfter": number(&visitor, "closetime", 0).max(0),
        "collapseAfter": number(&visitor, "collapsetime", 0).max(0),
        "closeButton": visitor.flag("closebutton"),
        "closeText": visitor.param("closetext"),
        "background": if visitor.flag("nobg") { String::new() } else { color("backcolor", "FFFFFF") },
        "border": if visitor.flag("noborder") { String::new() } else { color("bordercolor", "000000") },
        "leftToRight": visitor.flag("ltr"),
        // `n` or nothing is forever.
        "loops": number(&visitor, "loop", 0).max(0),
        "speed": number(&visitor, "speed", 3).clamp(1, 10),
        "pause": number(&visitor, "pause", 10).max(0),
        "transparent": transparent,
        "limited": visitor.flag("limited"),
        "marginLeft": margin("lmargin"),
        "marginRight": margin("rmargin"),
        "stickiness": number(&visitor, "stickyness", 5).clamp(0, 9),
        "offsetX": number(&visitor, "offsetx", 10),
        "offsetY": number(&visitor, "offsety", 10),
        "hide": visitor.flag("hide"),
        "hideAfter": number(&visitor, "delay", 90).max(0),
        "opacity": number(&visitor, "transparancy", 0).clamp(0, 100),
        "trail": visitor.flag("trail"),
        "alt": if ad.click_url.is_empty() { "" } else { ad.alt.as_str() },
        "url": served.click_url,
    });
    // The ad is written like any other script tag does, so that ads that write into the page
    // themselves end up inside the layer.
    let id = format!("reoxide-layer-{}", super::serve::random());
    let open = format!("<div id=\"{id}\" style=\"position:fixed;visibility:hidden\"><div>");
    let html = format!("{open}{}</div></div>", served.html);
    script.push_str(&format!("document.write({});\n", js_string(&html)));
    script.push_str(&call(&LAYER_JS, &[json!(id), options]));
    headers.insert(axum::http::header::CONTENT_TYPE, HeaderValue::clone(&JAVASCRIPT));
    (headers, script).into_response()
}
