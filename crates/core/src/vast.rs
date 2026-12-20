//! Video ads, and the VAST documents that tell players about them.
//!
//! Features of Revive's `openXVideoAds` and `apVideo` plugins: inline videos, overlays, ads of
//! other networks, companion banners and player events. Documents follow VAST 3.0, or 2.0 for
//! players that know nothing newer.

use std::io;

use quick_xml::Writer;
use quick_xml::events::{BytesCData, BytesDecl, BytesText, Event};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Size of overlays that have none of their own.
pub const OVERLAY_SIZE: (i32, i32) = (600, 40);

/// Where the video of a banner comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum VideoSource {
    /// Only an overlay can do without a video.
    #[default]
    None,
    /// The video was uploaded with the banner, so it has no address here.
    Upload,
    Url,
    /// The VAST document of another ad server has the video.
    Wrapped,
}

/// What a video banner adds to the fields all banners have.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
#[ts(export)]
pub struct Video {
    pub source: VideoSource,
    /// VAST document of another ad server. Only the impression URLs below are used besides it.
    pub wrapped_url: String,
    pub file_url: String,
    pub media_type: String,
    /// The same video in other formats.
    pub alternatives: Vec<MediaFile>,
    pub duration_seconds: u32,
    pub bitrate: u32,
    pub width: u32,
    pub height: u32,
    /// Where a click on the video leads. The click URL of the banner belongs to the overlay.
    pub click_url: String,
    pub skip_after_seconds: Option<u32>,
    /// Further addresses to call when the ad is shown.
    pub impression_urls: Vec<String>,
    /// Banner to show next to the player.
    pub companion_id: Option<i64>,
    pub overlay: Option<Overlay>,
}

impl Default for Video {
    fn default() -> Self {
        Self {
            source: VideoSource::None,
            wrapped_url: String::new(),
            file_url: String::new(),
            media_type: "video/mp4".into(),
            alternatives: Vec::new(),
            duration_seconds: 0,
            bitrate: 400,
            width: 640,
            height: 480,
            click_url: String::new(),
            skip_after_seconds: None,
            impression_urls: Vec::new(),
            companion_id: None,
            overlay: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct MediaFile {
    pub url: String,
    pub media_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "format", rename_all = "snake_case", deny_unknown_fields)]
#[ts(export)]
pub enum Overlay {
    Text {
        title: String,
        description: String,
        call: String,
    },
    /// The uploaded file of the banner.
    Image,
    /// The HTML of the banner.
    Html,
}

impl Overlay {
    /// Players have no text format, so text becomes simple HTML.
    pub fn text_html(title: &str, description: &str, call: &str) -> String {
        let text = html_escape::encode_text::<str>;
        format!(
            "<div style=\"font-family:arial,sans-serif;text-align:center\"><strong>{}</strong> \
             <span>{}</span> <strong>{}</strong></div>",
            text(title),
            text(description),
            text(call),
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Version {
    V2,
    #[default]
    V3,
}

/// Name of an event in statistics and URLs, and the names players use for it.
struct PlayerEvent {
    name: &'static str,
    linear: Option<&'static str>,
    overlay: Option<&'static str>,
    since: Version,
}

const fn event(
    name: &'static str,
    linear: Option<&'static str>,
    overlay: Option<&'static str>,
    since: Version,
) -> PlayerEvent {
    PlayerEvent { name, linear, overlay, since }
}

const PLAYER_EVENTS: &[PlayerEvent] = &[
    event("start", Some("start"), Some("creativeView"), Version::V2),
    event("firstquartile", Some("firstQuartile"), None, Version::V2),
    event("midpoint", Some("midpoint"), None, Version::V2),
    event("thirdquartile", Some("thirdQuartile"), None, Version::V2),
    event("complete", Some("complete"), None, Version::V2),
    event("mute", Some("mute"), None, Version::V2),
    event("unmute", Some("unmute"), None, Version::V2),
    event("pause", Some("pause"), None, Version::V2),
    event("resume", Some("resume"), None, Version::V2),
    event("replay", Some("rewind"), None, Version::V2),
    event("fullscreen", Some("fullscreen"), None, Version::V2),
    event("stop", Some("closeLinear"), Some("close"), Version::V2),
    event("skip", Some("skip"), None, Version::V3),
];

/// Names of all events, in the order statistics show them.
pub fn event_names() -> impl Iterator<Item = &'static str> {
    PLAYER_EVENTS.iter().map(|event| event.name)
}

#[derive(Debug, Clone, Default)]
pub struct Entry<'a> {
    pub ad_id: i64,
    /// What the player calls the place of the ad, so that it knows which ad goes where.
    pub place: String,
    pub title: &'a str,
    pub video: Option<&'a Video>,
    pub impression_urls: Vec<String>,
    /// Click URL of the video, or of the whole ad if it comes from another ad server.
    pub click_url: Option<String>,
    /// URLs that count player events, by `event_names`.
    pub event_urls: Vec<(&'static str, String)>,
    pub overlay: Option<OverlayMarkup>,
    pub companion: Option<Companion>,
}

#[derive(Debug, Clone)]
pub struct OverlayMarkup {
    pub width: i32,
    pub height: i32,
    pub resource: Resource,
    pub click_url: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Resource {
    Image { url: String, media_type: String },
    Html(String),
}

#[derive(Debug, Clone)]
pub struct Companion {
    pub width: i32,
    pub height: i32,
    pub html: String,
}

/// A VAST document with any number of ads. Without one, players go on with their content.
pub fn document(entries: &[Entry], version: Version) -> String {
    let mut writer = Xml(Writer::new(Vec::new()));
    writer.document(entries, version).expect("writing to memory does not fail");
    String::from_utf8(writer.0.into_inner()).expect("only strings were written")
}

struct Xml(Writer<Vec<u8>>);

type Attributes<'a> = &'a [(&'a str, &'a str)];

impl Xml {
    fn element(
        &mut self,
        name: &str,
        attributes: Attributes,
        content: impl FnOnce(&mut Self) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut start = quick_xml::events::BytesStart::new(name);
        for (key, value) in attributes {
            start.push_attribute((*key, clean(value).as_str()));
        }
        self.0.write_event(Event::Start(start.borrow()))?;
        content(self)?;
        self.0.write_event(Event::End(start.to_end()))
    }

    fn text(&mut self, name: &str, value: &str) -> io::Result<()> {
        self.element(name, &[], |xml| xml.0.write_event(Event::Text(BytesText::new(&clean(value)))))
    }

    fn cdata(&mut self, name: &str, attributes: Attributes, value: &str) -> io::Result<()> {
        self.element(name, attributes, |xml| {
            BytesCData::escaped(&clean(value))
                .try_for_each(|part| xml.0.write_event(Event::CData(part)))
        })
    }

    fn document(&mut self, entries: &[Entry], version: Version) -> io::Result<()> {
        self.0.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;
        let number = if version == Version::V2 { "2.0" } else { "3.0" };
        self.element("VAST", &[("version", number)], |xml| {
            for (index, entry) in entries.iter().enumerate() {
                let sequence = (index + 1).to_string();
                let mut attributes = vec![("id", entry.place.as_str())];
                if entries.len() > 1 && version == Version::V3 {
                    attributes.push(("sequence", &sequence));
                }
                xml.element("Ad", &attributes, |xml| xml.ad(entry, version))?;
            }
            Ok(())
        })
    }

    fn ad(&mut self, entry: &Entry, version: Version) -> io::Result<()> {
        let wrapped = entry.video.map(|video| video.wrapped_url.as_str());
        if let Some(url) = wrapped.filter(|url| !url.is_empty()) {
            return self.element("Wrapper", &[], |xml| {
                xml.text("AdSystem", "reoxide Ad Server")?;
                xml.cdata("VASTAdTagURI", &[], url)?;
                xml.impressions(entry)?;
                xml.element("Creatives", &[], |xml| {
                    xml.element("Creative", &[], |xml| {
                        xml.element("Linear", &[], |xml| {
                            xml.tracking(entry, version, true)?;
                            xml.clicks(entry.click_url.as_deref(), "ClickTracking")
                        })
                    })
                })
            });
        }
        self.element("InLine", &[], |xml| {
            xml.text("AdSystem", "reoxide Ad Server")?;
            xml.cdata("AdTitle", &[], entry.title)?;
            xml.impressions(entry)?;
            xml.element("Creatives", &[], |xml| xml.creatives(entry, version))
        })
    }

    fn impressions(&mut self, entry: &Entry) -> io::Result<()> {
        entry.impression_urls.iter().enumerate().try_for_each(|(index, url)| {
            let id = if index == 0 { "primary".to_owned() } else { format!("additional-{index}") };
            self.cdata("Impression", &[("id", &id)], url)
        })
    }

    fn creatives(&mut self, entry: &Entry, version: Version) -> io::Result<()> {
        let id = entry.ad_id.to_string();
        let attributes = [("id", id.as_str()), ("sequence", "1"), ("AdID", id.as_str())];
        let video = entry.video.filter(|video| !video.file_url.is_empty());
        if let Some(video) = video {
            self.element("Creative", &attributes, |xml| xml.linear(entry, video, version))?;
        }
        if let Some(overlay) = &entry.overlay {
            self.element("Creative", &attributes, |xml| {
                xml.element("NonLinearAds", &[], |xml| {
                    if video.is_none() {
                        xml.tracking(entry, version, false)?;
                    }
                    xml.overlay(overlay)
                })
            })?;
        }
        if let Some(companion) = &entry.companion {
            let size = (companion.width.to_string(), companion.height.to_string());
            self.element("Creative", &attributes, |xml| {
                xml.element("CompanionAds", &[], |xml| {
                    let size = [("width", size.0.as_str()), ("height", size.1.as_str())];
                    xml.element("Companion", &size, |xml| {
                        xml.cdata("HTMLResource", &[], &companion.html)
                    })
                })
            })?;
        }
        Ok(())
    }

    fn linear(&mut self, entry: &Entry, video: &Video, version: Version) -> io::Result<()> {
        let skip = video.skip_after_seconds.filter(|_| version == Version::V3).map(clock);
        let attributes: Vec<_> = skip.iter().map(|skip| ("skipoffset", skip.as_str())).collect();
        self.element("Linear", &attributes, |xml| {
            xml.text("Duration", &clock(video.duration_seconds))?;
            xml.tracking(entry, version, true)?;
            xml.clicks(entry.click_url.as_deref(), "ClickThrough")?;
            xml.element("MediaFiles", &[], |xml| {
                xml.media(video, &video.file_url, &video.media_type)?;
                let others = video.alternatives.iter();
                others
                    .filter(|file| file.media_type != video.media_type)
                    .try_for_each(|file| xml.media(video, &file.url, &file.media_type))
            })
        })
    }

    fn media(&mut self, video: &Video, url: &str, media_type: &str) -> io::Result<()> {
        let (bitrate, width, height) =
            (video.bitrate.to_string(), video.width.to_string(), video.height.to_string());
        let attributes = [
            ("delivery", "progressive"),
            ("type", media_type),
            ("bitrate", &bitrate),
            ("width", &width),
            ("height", &height),
        ];
        self.cdata("MediaFile", &attributes, url)
    }

    fn overlay(&mut self, overlay: &OverlayMarkup) -> io::Result<()> {
        let (width, height) = (overlay.width.to_string(), overlay.height.to_string());
        let size = [("width", width.as_str()), ("height", height.as_str())];
        self.element("NonLinear", &size, |xml| {
            match &overlay.resource {
                Resource::Image { url, media_type } => {
                    xml.cdata("StaticResource", &[("creativeType", media_type)], url)?;
                }
                Resource::Html(html) => xml.cdata("HTMLResource", &[], html)?,
            }
            overlay
                .click_url
                .iter()
                .try_for_each(|url| xml.cdata("NonLinearClickThrough", &[], url))
        })
    }

    fn clicks(&mut self, url: Option<&str>, name: &str) -> io::Result<()> {
        let Some(url) = url else { return Ok(()) };
        self.element("VideoClicks", &[], |xml| xml.cdata(name, &[], url))
    }

    fn tracking(&mut self, entry: &Entry, version: Version, linear: bool) -> io::Result<()> {
        if entry.event_urls.is_empty() {
            return Ok(());
        }
        self.element("TrackingEvents", &[], |xml| {
            for event in PLAYER_EVENTS {
                let player_name = match (event.name, version) {
                    _ if !linear => event.overlay,
                    ("stop", Version::V2) => Some("close"),
                    _ => event.linear,
                };
                let is_known = version == Version::V3 || event.since == Version::V2;
                let url = entry.event_urls.iter().find(|(name, _)| *name == event.name);
                if let (Some(name), Some((_, url)), true) = (player_name, url, is_known) {
                    xml.cdata("Tracking", &[("event", name)], url)?;
                }
            }
            Ok(())
        })
    }
}

/// XML has no way to write most control characters.
fn clean(value: &str) -> String {
    let is_allowed = |c: &char| {
        matches!(c, '\t' | '\n' | '\r')
            || !(c.is_ascii_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
    };
    value.chars().filter(is_allowed).collect()
}

fn clock(seconds: u32) -> String {
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use quick_xml::Reader;

    use super::*;

    /// Every element with its path, attributes and text, and proof that the document is valid.
    fn read(document: &str) -> Vec<(String, String)> {
        let mut reader = Reader::from_str(document);
        let mut path: Vec<String> = Vec::new();
        let mut found: Vec<(String, String)> = Vec::new();
        loop {
            match reader.read_event().unwrap() {
                Event::Start(start) => {
                    let mut name = start.name().as_ref().to_owned();
                    for attribute in start.attributes() {
                        let attribute = attribute.unwrap();
                        let key = attribute.key.as_ref().to_owned();
                        let value = attribute.value.to_string();
                        name.push_str(&format!("[{key}={value}]"));
                    }
                    path.push(name);
                    found.push((path.join("/"), String::new()));
                }
                Event::End(_) => {
                    path.pop();
                }
                Event::CData(text) => {
                    found.last_mut().unwrap().1.push_str(&text.into_inner());
                }
                Event::Text(text) => {
                    found.last_mut().unwrap().1.push_str(&text.into_inner());
                }
                Event::Eof => break,
                _ => {}
            }
        }
        assert!(path.is_empty());
        found
    }

    fn value<'a>(found: &'a [(String, String)], end: &str) -> &'a str {
        let matches: Vec<_> = found.iter().filter(|(path, _)| path.ends_with(end)).collect();
        assert_eq!(matches.len(), 1, "{end} in {found:#?}");
        &matches[0].1
    }

    fn video() -> Video {
        Video {
            file_url: "https://cdn.example/ad.mp4?a=1&b=2".into(),
            duration_seconds: 3725,
            skip_after_seconds: Some(5),
            alternatives: vec![
                MediaFile {
                    url: "https://cdn.example/ad.webm".into(),
                    media_type: "video/webm".into(),
                },
                MediaFile {
                    url: "https://cdn.example/old.mp4".into(),
                    media_type: "video/mp4".into(),
                },
            ],
            ..Video::default()
        }
    }

    fn entry(video: &Video) -> Entry<'_> {
        Entry {
            ad_id: 7,
            place: "pre-roll".into(),
            title: "Tricky ]]> title & <b>",
            video: Some(video),
            impression_urls: vec![
                "https://ads.example/view?b=7&z=1".into(),
                "https://x.example/".into(),
            ],
            click_url: Some("https://ads.example/click".into()),
            event_urls: event_names()
                .map(|name| (name, format!("https://ads.example/{name}")))
                .collect(),
            ..Entry::default()
        }
    }

    #[test]
    fn describes_an_inline_video() {
        let video = video();
        let found = read(&document(&[entry(&video)], Version::V3));
        assert_eq!(found[0].0, "VAST[version=3.0]");
        assert_eq!(value(&found, "InLine/AdTitle"), "Tricky ]]> title & <b>");
        assert_eq!(value(&found, "Impression[id=primary]"), "https://ads.example/view?b=7&z=1");
        assert_eq!(value(&found, "Impression[id=additional-1]"), "https://x.example/");
        assert_eq!(value(&found, "Linear[skipoffset=00:00:05]/Duration"), "01:02:05");
        assert_eq!(
            value(&found, "Tracking[event=firstQuartile]"),
            "https://ads.example/firstquartile"
        );
        assert_eq!(value(&found, "Tracking[event=skip]"), "https://ads.example/skip");
        assert_eq!(value(&found, "Tracking[event=closeLinear]"), "https://ads.example/stop");
        assert_eq!(value(&found, "VideoClicks/ClickThrough"), "https://ads.example/click");
        let media: Vec<_> = found.iter().filter(|(path, _)| path.contains("/MediaFile[")).collect();
        assert_eq!(media.len(), 2, "one file per format: {media:?}");
        assert_eq!(media[0].1, "https://cdn.example/ad.mp4?a=1&b=2");
        assert!(media[1].0.contains("[type=video/webm][bitrate=400][width=640][height=480]"));
    }

    #[test]
    fn older_players_get_what_they_know() {
        let video = video();
        let found = read(&document(&[entry(&video), entry(&video)], Version::V2));
        assert_eq!(found[0].0, "VAST[version=2.0]");
        let paths: Vec<_> = found.iter().map(|(path, _)| path.as_str()).collect();
        assert!(paths.iter().any(|path| path.ends_with("Tracking[event=close]")));
        for new in ["skipoffset", "event=skip", "closeLinear", "Ad[id=pre-roll][sequence"] {
            assert!(!paths.iter().any(|path| path.contains(new)), "{new}");
        }
    }

    #[test]
    fn several_ads_play_in_order() {
        let video = video();
        let second = Entry { place: "mid-roll".into(), ..entry(&video) };
        let found = read(&document(&[entry(&video), second], Version::V3));
        for ad in ["Ad[id=pre-roll][sequence=1]", "Ad[id=mid-roll][sequence=2]"] {
            let ad = format!("VAST[version=3.0]/{ad}");
            assert!(found.iter().any(|(path, _)| *path == ad), "{ad}");
        }
    }

    #[test]
    fn describes_overlays_and_companions() {
        let video = Video { file_url: String::new(), ..Video::default() };
        let overlay = OverlayMarkup {
            width: 600,
            height: 40,
            resource: Resource::Image {
                url: "https://ads.example/o.png".into(),
                media_type: "image/png".into(),
            },
            click_url: Some("https://ads.example/click".into()),
        };
        let companion = Companion { width: 300, height: 250, html: "<b>Hi</b>".into() };
        let ad = Entry { overlay: Some(overlay), companion: Some(companion), ..entry(&video) };
        let found = read(&document(&[ad], Version::V3));
        assert!(!found.iter().any(|(path, _)| path.contains("Linear/")));
        assert!(!found.iter().any(|(path, _)| path.contains("MediaFiles")));
        let image = "NonLinear[width=600][height=40]/StaticResource[creativeType=image/png]";
        assert_eq!(value(&found, image), "https://ads.example/o.png");
        assert_eq!(value(&found, "NonLinearClickThrough"), "https://ads.example/click");
        assert_eq!(value(&found, "Tracking[event=creativeView]"), "https://ads.example/start");
        assert_eq!(value(&found, "Companion[width=300][height=250]/HTMLResource"), "<b>Hi</b>");
    }

    #[test]
    fn overlays_on_a_video_are_tracked_with_the_video() {
        let video = video();
        let overlay = OverlayMarkup {
            width: 600,
            height: 40,
            resource: Resource::Html("<b>Hi</b>".into()),
            click_url: None,
        };
        let ad = Entry { overlay: Some(overlay), click_url: None, ..entry(&video) };
        let found = read(&document(&[ad], Version::V3));
        assert_eq!(value(&found, "NonLinear[width=600][height=40]/HTMLResource"), "<b>Hi</b>");
        assert_eq!(value(&found, "Tracking[event=start]"), "https://ads.example/start");
        assert!(!found.iter().any(|(path, _)| path.contains("NonLinearAds/TrackingEvents")));
        assert!(!found.iter().any(|(path, _)| path.contains("Clicks")));
        assert!(!found.iter().any(|(path, _)| path.contains("NonLinearClickThrough")));
    }

    #[test]
    fn points_to_the_document_of_another_network() {
        let video = Video { wrapped_url: "https://other.example/vast?a=1&b=2".into(), ..video() };
        let found = read(&document(&[entry(&video)], Version::V3));
        assert_eq!(value(&found, "Wrapper/VASTAdTagURI"), "https://other.example/vast?a=1&b=2");
        assert_eq!(value(&found, "VideoClicks/ClickTracking"), "https://ads.example/click");
        assert!(!found.iter().any(|(path, _)| path.contains("MediaFile")));
    }

    #[test]
    fn no_ad_is_an_empty_document() {
        let expected = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><VAST version=\"3.0\"></VAST>";
        assert_eq!(document(&[], Version::V3), expected);
    }

    #[test]
    fn control_characters_do_not_break_the_document() {
        let video = video();
        let ad = Entry { title: "a\u{1}b\u{ffff}c\td", ..entry(&video) };
        assert_eq!(value(&read(&document(&[ad], Version::V3)), "AdTitle"), "abc\td");
    }

    #[test]
    fn text_overlays_are_escaped() {
        assert_eq!(
            Overlay::text_html("<script>", "a & b", "Buy"),
            "<div style=\"font-family:arial,sans-serif;text-align:center\">\
             <strong>&lt;script&gt;</strong> <span>a &amp; b</span> <strong>Buy</strong></div>"
        );
    }

    #[test]
    fn ads_without_event_urls_have_no_tracking_events() {
        let video = video();
        let ad = Entry { event_urls: Vec::new(), ..entry(&video) };
        let found = read(&document(&[ad], Version::V3));
        assert!(!found.iter().any(|(path, _)| path.contains("TrackingEvents")));
        assert_eq!(value(&found, "VideoClicks/ClickThrough"), "https://ads.example/click");
    }

    #[test]
    fn players_close_overlays_and_linear_ads_by_different_names() {
        let stop = event("stop", Some("closeLinear"), Some("close"), Version::V2);
        let listed = PLAYER_EVENTS.iter().find(|event| event.name == stop.name).unwrap();
        assert_eq!(
            (listed.linear, listed.overlay, listed.since),
            (stop.linear, stop.overlay, stop.since)
        );
    }
}
