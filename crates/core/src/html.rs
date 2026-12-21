//! Adds click tracking to the code of HTML banners.
//!
//! Rules from Revive's `phpAds_getBannerCache`.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use url::form_urlencoded;

fn pattern(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

static LINK: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?is)<a(\s[^>]*?)href\s*=\s*(?:"((?:https?:)?//[^"]*)"|'((?:https?:)?//[^']*)')([^>]*?)\s*>"#,
    )
});
static TARGET: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?is)\btarget\s*=\s*(?:"[^"]*"|'[^']*')"#));
static CLICK_TAG: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?is)(clickTAG)\s?=\s?([^'"{]+?)(['"])"#));
static NO_SCRIPT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?is)<noscript>.*?</noscript>"));
static CLICKABLE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)<(a|area|form|script|object|iframe)\s"));

/// Sends the links of an HTML banner through the click counter. If it has nothing to click on, it
/// becomes a link to `click_url` as a whole. `rewrite` is off for code that tracks its own links.
pub fn track_clicks(code: &str, click_url: &str, rewrite: bool) -> String {
    let mut code = code.to_owned();
    if rewrite {
        code = LINK.replace_all(&code, track_link).into_owned();
        code = CLICK_TAG
            .replace_all(&code, |tag: &Captures| {
                let destination = encode(&html_escape::decode_html_entities(&tag[2]));
                format!("{}={{clickurl_enc}}{destination}{}", &tag[1], &tag[3])
            })
            .into_owned();
    }
    let visible = NO_SCRIPT.replace_all(&code, "");
    if !click_url.is_empty() && !CLICKABLE.is_match(&visible) {
        code = format!("<a href=\"{{clickurl_html}}\" target=\"{{target}}\">{code}</a>");
    }
    code
}

fn track_link(link: &Captures) -> String {
    // LINK has the address in double quotes (group 2) or else in single quotes (group 3).
    let (quote, destination) = match link.get(2) {
        Some(url) => ('"', url.as_str()),
        None => ('\'', &link[3]),
    };
    let destination = encode(&html_escape::decode_html_entities(destination));
    let attributes = [&link[1], &link[4]]
        .map(|attributes| TARGET.replace_all(attributes, "").trim().to_owned())
        .into_iter()
        .filter(|attributes| !attributes.is_empty())
        .fold(String::new(), |all, attributes| format!("{all} {attributes}"));
    format!(
        "<a href={quote}{{clickurl_html}}{destination}{quote} \
         target={quote}{{target}}{quote}{attributes}>"
    )
}

fn encode(value: &str) -> String {
    form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_go_through_the_counter() {
        assert_eq!(
            track_clicks(
                "<a class='x' target=\"_top\" href='https://a.example/?b=1&amp;c=2' id=\"y\">Hi</a>",
                "",
                true
            ),
            "<a href='{clickurl_html}https%3A%2F%2Fa.example%2F%3Fb%3D1%26c%3D2' \
             target='{target}' class='x' id=\"y\">Hi</a>"
        );
        assert_eq!(
            track_clicks("<A HREF = \"//a.example/\">1</A><a href='//b.example/'>2</a>", "", true),
            "<a href=\"{clickurl_html}%2F%2Fa.example%2F\" target=\"{target}\">1</A>\
             <a href='{clickurl_html}%2F%2Fb.example%2F' target='{target}'>2</a>"
        );
    }

    #[test]
    fn other_links_stay_as_they_are() {
        for code in [
            "<a href='{clickurl}https://a.example/'>x</a>",
            "<a href='#top'>x</a>",
            "<a href='mailto:a@b.example'>x</a>",
            "<link href='https://a.example/x.css'>",
        ] {
            assert_eq!(track_clicks(code, "", true), code);
        }
        let link = "<a href='https://a.example/'>x</a>";
        assert_eq!(track_clicks(link, "https://b.example/", false), link);
    }

    #[test]
    fn code_without_anything_to_click_becomes_a_link() {
        let wrapped = "<a href=\"{clickurl_html}\" target=\"{target}\"><b>x</b></a>";
        assert_eq!(track_clicks("<b>x</b>", "https://a.example/", true), wrapped);
        assert_eq!(track_clicks("<b>x</b>", "https://a.example/", false), wrapped);
        assert_eq!(track_clicks("<b>x</b>", "", true), "<b>x</b>");
        let script = "<script src='x.js'></script>";
        assert_eq!(track_clicks(script, "https://a.example/", true), script);
        let hidden = "<b>x</b><noscript><a href='#'>y</a></noscript>";
        assert!(track_clicks(hidden, "https://a.example/", true).starts_with("<a href="));
    }

    #[test]
    fn click_tags_are_rewritten() {
        assert_eq!(
            track_clicks("<embed src='a.swf?clickTAG=https://a.example/?b&amp;c'>", "", true),
            "<embed src='a.swf?clickTAG={clickurl_enc}https%3A%2F%2Fa.example%2F%3Fb%26c'>"
        );
    }
}
