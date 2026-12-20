//! Code to put on websites, in emails and in video players.
//!
//! The same kinds of tags and options as Revive's invocation tag plugins, with this server's
//! addresses.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use reoxide_entity::enums::{Permission, VariableMethod, ZoneKind};
use reoxide_entity::{tracker_variable, zone};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use url::form_urlencoded;

use super::access::Actor;
use super::error::Error;
use crate::app::App;
use crate::delivery::tags::{js_string, tag_id};

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/zones/{id}/tags/{kind}", get(zone_tag))
        .route("/websites/{id}/tags/{kind}", get(website_tags))
        .route("/tags/{kind}", get(direct_tag))
        .route("/trackers/{id}/tags/{kind}", get(tracker_tag))
}

/// Replaced by whoever puts the code into a page, so that nothing in between caches it.
const RANDOM: &str = "INSERT_RANDOM_NUMBER_HERE";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TagKind {
    Async,
    Javascript,
    Iframe,
    Image,
    Popup,
    Layer,
    Email,
    Vast,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct Tag {
    /// Goes into the page once, however many zones it has.
    pub header: Option<String>,
    pub code: String,
}

impl TagKind {
    /// Whether a zone's ads can be shown this way.
    pub fn suits(self, zone: ZoneKind) -> bool {
        use TagKind::*;
        match zone {
            ZoneKind::Banner | ZoneKind::Interstitial | ZoneKind::Popup => {
                !matches!(self, Email | Vast)
            }
            ZoneKind::Text => matches!(self, Async | Javascript),
            ZoneKind::Email => self == Email,
            ZoneKind::VideoInline | ZoneKind::VideoOverlay => self == Vast,
        }
    }

    /// The options a tag understands. All others are left out.
    fn options(self) -> &'static [&'static str] {
        match self {
            Self::Async => &["target", "source", "block", "blockcampaign", "ct0"],
            Self::Javascript => {
                &["target", "source", "withtext", "block", "blockcampaign", "charset", "ct0"]
            }
            Self::Iframe => &["target", "source", "refresh", "resize", "ct0"],
            Self::Image | Self::Email => &["source"],
            Self::Popup => &[
                "target",
                "source",
                "left",
                "top",
                "timeout",
                "delay",
                "toolbars",
                "location",
                "menubar",
                "status",
                "resizable",
                "scrollbars",
                "ct0",
            ],
            Self::Layer => &[
                "target",
                "source",
                "layerstyle",
                "align",
                "valign",
                "padding",
                "shifth",
                "shiftv",
                "closetime",
                "collapsetime",
                "closebutton",
                "closetext",
                "backcolor",
                "bordercolor",
                "nobg",
                "noborder",
                "ltr",
                "loop",
                "speed",
                "pause",
                "transparent",
                "limited",
                "lmargin",
                "rmargin",
                "stickyness",
                "offsetx",
                "offsety",
                "hide",
                "delay",
                "transparancy",
                "trail",
                "ct0",
            ],
            Self::Vast => &["version", "skipoffset", "source", "block", "blockcampaign"],
        }
    }
}

/// Options that are on or off. All of them are off without being named. Whether the background is
/// transparent is not among them, as that is on for floating layers.
const SWITCHES: [&str; 17] = [
    "block",
    "blockcampaign",
    "withtext",
    "resize",
    "toolbars",
    "location",
    "menubar",
    "status",
    "resizable",
    "scrollbars",
    "closebutton",
    "nobg",
    "noborder",
    "ltr",
    "limited",
    "hide",
    "trail",
];

type Options = HashMap<String, String>;
type Params = Vec<(&'static str, String)>;

fn params(kind: TagKind, ad: (&'static str, String), options: &Options) -> Params {
    let mut params = vec![ad];
    params.extend(kind.options().iter().filter_map(|name| {
        let value = options.get(*name).map(|value| value.trim())?;
        let is_set = !value.is_empty() && !(value == "0" && SWITCHES.contains(name));
        is_set.then(|| (*name, value.to_owned()))
    }));
    params
}

fn query<'a>(params: impl IntoIterator<Item = &'a (&'static str, String)>) -> String {
    form_urlencoded::Serializer::new(String::new()).extend_pairs(params).finish()
}

fn attribute(text: &str) -> String {
    html_escape::encode_quoted_attribute(text).into_owned()
}

struct Writer<'a> {
    /// Base of all delivery addresses.
    url: String,
    id: String,
    options: &'a Options,
}

impl Writer<'_> {
    fn new<'a>(app: &App, options: &'a Options) -> Writer<'a> {
        Writer { url: format!("{}/d", app.options.delivery_url), id: tag_id(app), options }
    }

    fn option(&self, name: &str) -> &str {
        self.options.get(name).map_or("", |value| value.trim())
    }

    /// An image with a link, which is remembered by a name of its own in the viewer's browser.
    fn image(&self, ad: &(&'static str, String)) -> String {
        let name = format!("a{:07x}", rand::random::<u32>() >> 4);
        let mut view = params(TagKind::Image, ad.clone(), self.options);
        view.extend([("cb", RANDOM.to_owned()), ("n", name.clone())]);
        // Some browsers keep no cookies of other websites. A click there can still be told apart if
        // the zone has only one ad.
        let click = [ad.clone(), ("n", name), ("cb", RANDOM.to_owned())];
        self.linked_image(&query(&click), &query(&view))
    }

    fn linked_image(&self, click: &str, view: &str) -> String {
        let target = Some(self.option("target")).filter(|target| !target.is_empty());
        format!(
            "<a href=\"{}\" target=\"{}\"><img src=\"{}\" border=\"0\" alt=\"\"></a>",
            attribute(&format!("{}/click?{click}", self.url)),
            attribute(target.unwrap_or("_blank")),
            attribute(&format!("{}/image?{view}", self.url)),
        )
    }

    fn tag(
        &self,
        kind: TagKind,
        ad: (&'static str, String),
        size: (Option<i32>, Option<i32>),
        has_images: bool,
    ) -> Tag {
        Tag {
            header: (kind == TagKind::Async).then(|| self.loader()),
            code: self.write(kind, ad, size, has_images),
        }
    }

    fn write(
        &self,
        kind: TagKind,
        ad: (&'static str, String),
        size: (Option<i32>, Option<i32>),
        has_images: bool,
    ) -> String {
        let params = params(kind, ad.clone(), self.options);
        let url = &self.url;
        match kind {
            TagKind::Async => self.slot(&params),
            TagKind::Javascript => {
                let script = js_string(&format!("{url}/ad.js?{}", query(&params)));
                let image = if has_images {
                    format!("\n<noscript>{}</noscript>", self.image(&ad))
                } else {
                    String::new()
                };
                format!(
                    "<script>\n\
                     (function (d) {{\n  \
                       var u = {script} + '&cb=' + Math.random().toString(36).slice(2) +\n    \
                         '&loc=' + encodeURIComponent(location.href);\n  \
                       if (d.referrer) u += '&referer=' + encodeURIComponent(d.referrer);\n  \
                       if (window.reoxidePage) u += '&context=' + encodeURIComponent(window.reoxidePage);\n  \
                       d.write('<script src=\"' + u.replace(/&/g, '&amp;') + '\"><\\/script>');\n\
                     }})(document);\n\
                     </script>{image}"
                )
            }
            TagKind::Iframe => {
                let mut params = params;
                params.push(("cb", RANDOM.to_owned()));
                let length = |name: &str, own: Option<i32>| {
                    let wanted = self.option(name).parse().ok().filter(|length: &i32| *length > 0);
                    let length = wanted.or(own.filter(|length| *length > 0));
                    length.map_or(String::new(), |length| format!(" {name}=\"{length}\""))
                };
                let transparent = matches!(self.option("transparent"), "1" | "t");
                format!(
                    "<iframe src=\"{}\" frameborder=\"0\" scrolling=\"no\"{}{}{} \
                     allow=\"autoplay\">{}</iframe>",
                    attribute(&format!("{url}/frame?{}", query(&params))),
                    length("width", size.0),
                    length("height", size.1),
                    if transparent { " allowtransparency=\"true\"" } else { "" },
                    self.image(&ad),
                )
            }
            TagKind::Image => self.image(&ad),
            TagKind::Popup | TagKind::Layer => {
                let mut params = params;
                params.push(("cb", RANDOM.to_owned()));
                let script = if kind == TagKind::Popup { "popup.js" } else { "layer.js" };
                let address = attribute(&format!("{url}/{script}?{}", query(&params)));
                format!("<script src=\"{address}\"></script>")
            }
            // Mail programs keep no cookies, so the click finds the ad through the zone.
            TagKind::Email => {
                let mut view = params.clone();
                view.push(("cb", RANDOM.to_owned()));
                self.linked_image(&query(&[ad]), &query(&view))
            }
            TagKind::Vast => format!("{url}/vast?{}", query(&params)),
        }
    }

    /// Where an asynchronous tag puts its ad.
    fn slot(&self, params: &Params) -> String {
        let attributes: String = params
            .iter()
            .map(|(name, value)| format!(" data-reoxide-{name}=\"{}\"", attribute(value)))
            .collect();
        format!("<ins{attributes} data-reoxide-id=\"{}\"></ins>", self.id)
    }

    /// Fills all slots of a page with one request.
    fn loader(&self) -> String {
        format!("<script async src=\"{}\"></script>", attribute(&format!("{}/async.js", self.url)))
    }
}

fn require_offered(app: &App, kind: TagKind) -> Result<(), Error> {
    if app.snapshot.load().settings.banners.disabled_tags.contains(&kind) {
        return Err(Error::refused("This type of invocation code is not allowed"));
    }
    Ok(())
}

async fn zone_tag(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((id, kind)): Path<(i64, TagKind)>,
    Query(options): Query<Options>,
) -> Result<Json<Tag>, Error> {
    let zone = actor.zone(&app.db, id).await?;
    actor.require(Permission::ZoneInvocation)?;
    if !kind.suits(zone.kind) {
        return Err(Error::refused("This tag does not suit the zone"));
    }
    require_offered(&app, kind)?;
    let ad = ("zoneid", id.to_string());
    let has_images = zone.kind != ZoneKind::Text;
    let writer = Writer::new(&app, &options);
    Ok(Json(writer.tag(kind, ad, (zone.width, zone.height), has_images)))
}

/// The script that a page with `page_code` needs.
pub fn page_script(app: &App) -> String {
    Writer::new(app, &Options::new()).loader()
}

/// What shows a zone on a page that this server writes itself.
pub fn page_code(app: &App, zone: &zone::Model) -> String {
    let kind = match zone.kind {
        ZoneKind::Banner | ZoneKind::Text => TagKind::Async,
        ZoneKind::Interstitial => TagKind::Layer,
        ZoneKind::Popup => TagKind::Popup,
        ZoneKind::Email => TagKind::Email,
        ZoneKind::VideoInline | ZoneKind::VideoOverlay => TagKind::Vast,
    };
    let options = Options::new();
    let ad = ("zoneid", zone.id.to_string());
    let code = Writer::new(app, &options).write(kind, ad, (zone.width, zone.height), true);
    let code = code.replace(RANDOM, &rand::random::<u32>().to_string());
    if kind == TagKind::Vast {
        // Only a player can do something with it.
        let url = attribute(&code);
        return format!("<a href=\"{url}\">{url}</a>");
    }
    code
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum WebsiteTagKind {
    Async,
    /// All zones in one request, for pages that write their ads while they load.
    Page,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct WebsiteTags {
    /// Goes into the page once.
    pub header: String,
    pub zones: Vec<ZoneTag>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ZoneTag {
    pub id: i64,
    pub name: String,
    pub kind: ZoneKind,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub code: String,
}

async fn website_tags(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((id, kind)): Path<(i64, WebsiteTagKind)>,
    Query(options): Query<Options>,
) -> Result<Json<WebsiteTags>, Error> {
    let website = actor.website(&app.db, id).await?;
    actor.require(Permission::ZoneInvocation)?;
    if kind == WebsiteTagKind::Async {
        require_offered(&app, TagKind::Async)?;
    }
    let zones = zone::Entity::find()
        .filter(zone::Column::WebsiteId.eq(website.id))
        .order_by_asc(zone::Column::Name)
        .all(&app.db)
        .await?;
    let writer = Writer::new(&app, &options);
    let header = match kind {
        WebsiteTagKind::Async => writer.loader(),
        WebsiteTagKind::Page => {
            let mut header = String::new();
            let source = writer.option("source");
            if !source.is_empty() {
                header = format!("<script>var reoxideSource = {};</script>\n", js_string(source));
            }
            let address = attribute(&format!("{}/page.js?id={id}", writer.url));
            header + &format!("<script src=\"{address}\"></script>")
        }
    };
    let zones = zones.into_iter().filter_map(|zone| {
        let code = match (kind, zone.kind) {
            (_, ZoneKind::Email | ZoneKind::VideoInline | ZoneKind::VideoOverlay) => return None,
            (WebsiteTagKind::Async, _) => {
                let ad = ("zoneid", zone.id.to_string());
                writer.slot(&params(TagKind::Async, ad, &options))
            }
            (WebsiteTagKind::Page, ZoneKind::Popup) => {
                format!("<script>reoxideShowPopup('{}');</script>", zone.id)
            }
            (WebsiteTagKind::Page, _) => format!("<script>reoxideShow('{}');</script>", zone.id),
        };
        let zone::Model { id, name, kind, width, height, .. } = zone;
        Some(ZoneTag { id, name, kind, width, height, code })
    });
    Ok(Json(WebsiteTags { header, zones: zones.collect() }))
}

/// A tag that names ads instead of a zone.
async fn direct_tag(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(kind): Path<TagKind>,
    Query(options): Query<Options>,
) -> Result<Json<Tag>, Error> {
    actor.manager()?;
    if !app.snapshot.load().settings.delivery.offer_direct || kind == TagKind::Vast {
        return Err(Error::Forbidden);
    }
    require_offered(&app, kind)?;
    let writer = Writer::new(&app, &options);
    let id = |name: &str| writer.option(name).parse::<i64>().ok().filter(|id| *id > 0);
    let (ad, size) = if let Some(id) = id("bannerid") {
        let banner = actor.banner(&app.db, id).await?;
        (("bannerid", id.to_string()), (Some(banner.width), Some(banner.height)))
    } else if let Some(id) = id("campaignid") {
        actor.campaign(&app.db, id).await?;
        (("campaignid", id.to_string()), (None, None))
    } else if !writer.option("what").is_empty() {
        (("what", writer.option("what").to_owned()), (None, None))
    } else {
        return Err(Error::field("what", "Required"));
    };
    // Without cookies, only a single banner can be found again by the click.
    if kind == TagKind::Email && ad.0 != "bannerid" {
        return Err(Error::field("bannerid", "Required"));
    }
    Ok(Json(writer.tag(kind, ad, size, true)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TrackerTagKind {
    Javascript,
    Image,
}

#[derive(Debug, Deserialize)]
struct TrackerTagOptions {
    append: Option<String>,
}

/// Code for the page people see after buying something.
async fn tracker_tag(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((id, kind)): Path<(i64, TrackerTagKind)>,
    Query(options): Query<TrackerTagOptions>,
) -> Result<Json<Tag>, Error> {
    let db = &app.db;
    let tracker = actor.tracker(db, id).await?;
    actor.manager()?;
    let variables = tracker_variable::Entity::find()
        .filter(tracker_variable::Column::TrackerId.eq(id))
        .order_by_asc(tracker_variable::Column::Id)
        .all(db)
        .await?;
    Ok(Json(Tag {
        header: None,
        code: conversion_tag(
            &format!("{}/d", app.options.delivery_url),
            id,
            kind,
            tracker.variable_method,
            &variables,
            options.append.as_deref() == Some("1"),
        ),
    }))
}

/// The codes of a tracker follow a conversion that was recorded, or every time if `append` is set
/// (`generateJavascriptTrackerCode` in Revive).
fn conversion_tag(
    url: &str,
    id: i64,
    kind: TrackerTagKind,
    method: VariableMethod,
    variables: &[tracker_variable::Model],
    append: bool,
) -> String {
    // Values the shop has to fill in. Percent signs must survive, so they are not encoded.
    let placeholder = |name: &str| format!("%%{}_VALUE%%", name.to_uppercase());
    let mut address = format!("{url}/conversion?trackerid={id}&cb={RANDOM}");
    for variable in variables {
        address += &format!("&{}={}", variable.name, placeholder(&variable.name));
    }
    let image = format!("<img src=\"{}\" width=\"1\" height=\"1\" alt=\"\">", attribute(&address));
    if kind == TrackerTagKind::Image {
        return image;
    }
    let mut code = String::new();
    if matches!(method, VariableMethod::Default | VariableMethod::Js) && !variables.is_empty() {
        code.push_str("<script>\n");
        for variable in variables {
            let value = js_string(&placeholder(&variable.name));
            code += &format!("var {} = {value};\n", variable.name);
        }
        code.push_str("</script>\n");
    }
    let append = if append { "&append=1" } else { "" };
    let script = attribute(&format!("{url}/conversion.js?trackerid={id}{append}&cb={RANDOM}"));
    code + &format!("<script src=\"{script}\"></script>\n<noscript>{image}</noscript>")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(kind: TagKind, options: &[(&str, &str)]) -> String {
        let options =
            options.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect::<Options>();
        let url = "https://ads.example/d".to_owned();
        let writer = Writer { url, id: "abc".into(), options: &options };
        writer.write(kind, ("zoneid", "5".into()), (Some(468), Some(60)), true)
    }

    #[test]
    fn async_tags_carry_their_options_as_attributes() {
        let code = write(TagKind::Async, &[("target", "_top"), ("block", "1"), ("refresh", "5")]);
        assert_eq!(
            code,
            "<ins data-reoxide-zoneid=\"5\" data-reoxide-target=\"_top\" data-reoxide-block=\"1\" \
             data-reoxide-id=\"abc\"></ins>"
        );
    }

    #[test]
    fn options_cannot_break_out_of_the_code() {
        let hostile = [("source", "\"'><script>x</script>&"), ("ct0", "https://a.example/?\"")];
        for kind in [TagKind::Async, TagKind::Javascript, TagKind::Iframe, TagKind::Layer] {
            let code = write(kind, &hostile);
            assert!(!code.contains("<script>x"), "{code}");
            assert!(!code.contains("'><"), "{code}");
        }
    }

    #[test]
    fn frames_use_the_size_of_the_zone_unless_told_otherwise() {
        let code = write(TagKind::Iframe, &[("width", "300"), ("refresh", "30")]);
        assert!(code.contains("width=\"300\" height=\"60\""), "{code}");
        assert!(code.contains("frame?zoneid=5&amp;refresh=30&amp;cb=INSERT"), "{code}");
        assert!(code.contains("image?zoneid=5"), "{code}");
    }

    #[test]
    fn clicks_on_images_say_where_they_come_from() {
        let code = write(TagKind::Image, &[]);
        assert!(code.contains("/d/click?zoneid=5&amp;n="), "{code}");
        assert!(code.contains("/d/image?zoneid=5&amp;"), "{code}");
    }

    #[test]
    fn email_tags_need_no_cookie() {
        let code = write(TagKind::Email, &[]);
        assert!(code.contains("href=\"https://ads.example/d/click?zoneid=5\""), "{code}");
        assert!(!code.contains("&amp;n="), "{code}");
    }

    #[test]
    fn conversion_tags_ask_for_the_values() {
        let variable = tracker_variable::Model {
            id: 1,
            tracker_id: 7,
            name: "total".into(),
            description: String::new(),
            data_type: reoxide_entity::enums::VariableType::Numeric,
            purpose: None,
            reject_if_empty: false,
            is_unique: false,
            unique_window: 0,
            code: String::new(),
            hidden: false,
        };
        let write = |kind, method| {
            conversion_tag(
                "https://ads.example/d",
                7,
                kind,
                method,
                std::slice::from_ref(&variable),
                true,
            )
        };
        let code = write(TrackerTagKind::Javascript, VariableMethod::Js);
        assert!(
            code.starts_with("<script>\nvar total = \"%%TOTAL_VALUE%%\";\n</script>"),
            "{code}"
        );
        assert!(code.contains("conversion.js?trackerid=7&amp;append=1&amp;cb="), "{code}");
        let code = write(TrackerTagKind::Javascript, VariableMethod::Dom);
        assert!(code.starts_with("<script src="), "values are read from the page: {code}");
        let code = write(TrackerTagKind::Image, VariableMethod::Js);
        assert!(code.ends_with("&amp;total=%%TOTAL_VALUE%%\" width=\"1\" height=\"1\" alt=\"\">"));
    }

    #[test]
    fn zones_take_only_the_tags_that_can_show_their_ads() {
        use TagKind::*;
        let suiting = |zone| {
            let all = [Async, Javascript, Iframe, Image, Popup, Layer, Email, Vast];
            all.into_iter().filter(|kind| kind.suits(zone)).collect::<Vec<_>>()
        };
        assert_eq!(suiting(ZoneKind::Popup), [Async, Javascript, Iframe, Image, Popup, Layer]);
        assert_eq!(suiting(ZoneKind::Text), [Async, Javascript]);
        assert_eq!(suiting(ZoneKind::Email), [Email]);
        assert_eq!(suiting(ZoneKind::VideoInline), [Vast]);
        assert_eq!(suiting(ZoneKind::VideoOverlay), [Vast]);
    }

    #[test]
    fn scripts_for_text_ads_have_no_image_without_scripts() {
        let options = Options::new();
        let writer =
            Writer { url: "https://ads.example/d".into(), id: "abc".into(), options: &options };
        let code = writer.write(TagKind::Javascript, ("zoneid", "5".into()), (None, None), false);
        assert!(code.ends_with("</script>"), "{code}");
        assert!(write(TagKind::Javascript, &[]).contains("<noscript><a href="));
    }

    #[test]
    fn frames_can_be_transparent() {
        let code = write(TagKind::Iframe, &[("transparent", "1")]);
        assert!(code.contains(" allowtransparency=\"true\" allow=\"autoplay\""), "{code}");
        assert!(!write(TagKind::Iframe, &[("transparent", "0")]).contains("allowtransparency"));
    }

    #[test]
    fn conversion_tags_without_variables_ask_for_nothing() {
        let code = conversion_tag(
            "https://ads.example/d",
            7,
            TrackerTagKind::Javascript,
            VariableMethod::Js,
            &[],
            false,
        );
        assert!(
            code.starts_with(
                "<script src=\"https://ads.example/d/conversion.js?trackerid=7&amp;cb="
            ),
            "{code}"
        );
    }

    #[test]
    fn nothing_is_a_number_too() {
        let options = [("padding", "0"), ("hide", "0"), ("trail", "1"), ("offsetx", " ")];
        let options = options.map(|(name, value)| (name.to_owned(), value.to_owned())).into();
        let ad = ("zoneid", "7".to_owned());
        let expected = [ad.clone(), ("padding", "0".into()), ("trail", "1".into())];
        assert_eq!(params(TagKind::Layer, ad, &options), expected);
    }
}
