//! The HTML version of an email. It says what the text says, word for word, as spam filters compare
//! the two, and adds the logo, links and a table for the numbers that the text aligns in columns.

use std::sync::LazyLock;

use linkify::{LinkFinder, LinkKind};
use maud::{DOCTYPE, Html, html};
use regex::Regex;

/// Content-ID of the logo, which is part of the email and not loaded from anywhere.
pub const LOGO_ID: &str = "logo@reoxide";
/// `logo.svg` as a picture, as many mail clients show no SVG.
pub static LOGO: &[u8] = include_bytes!("logo.png");

/// `Label:   value`, as the text aligns numbers.
static ALIGNED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*([^:]+?):\s{2,}(\S.*?)\s*$").expect("valid"));

const TEXT: &str = "#1b2b2a";
const MUTED: &str = "#557370";
const LINE: &str = "#dde3e1";
const BACKGROUND: &str = "#f4f6f5";
/// Every cell with words says how they look, as not all mail clients pass it on to nested tables.
const FONT: &str = "font-family:Arial,Helvetica,sans-serif;font-size:15px";

#[derive(Debug, PartialEq)]
enum Block<'a> {
    Lines(Vec<&'a str>),
    Numbers(Vec<(&'a str, &'a str)>),
    Rule,
}

/// Tables and attributes rather than CSS where they do the same, as mail clients understand them
/// better. Each block is a row of its own.
pub fn render(subject: &str, text: &str) -> String {
    let page = html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { (subject) }
            }
            body bgcolor=(BACKGROUND) {
                table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" bgcolor=(BACKGROUND) {
                    tr { td align="center" style="padding:24px 12px" {
                        table role="presentation" width="600" cellpadding="0" cellspacing="0" border="0" bgcolor="#ffffff" {
                            tr { td style="padding:24px 32px 16px" {
                                img src={ "cid:" (LOGO_ID) } width="240" height="33" border="0" alt="reoxide Ad Server";
                            } }
                            @for block in blocks(text) {
                                tr { td style="padding:0 32px 16px" { (show(&block)) } }
                            }
                            tr { td style="padding:0 0 8px" {} }
                        }
                    } }
                }
            }
        }
    };
    page.into_string()
}

/// Paragraphs are apart by an empty line. Within one, rules and aligned numbers stand out.
fn blocks(text: &str) -> Vec<Block<'_>> {
    let mut blocks = Vec::new();
    let mut is_new = true;
    for line in text.lines() {
        if line.trim().is_empty() {
            is_new = true;
            continue;
        }
        let last = if is_new { None } else { blocks.last_mut() };
        is_new = false;
        if is_rule(line) {
            blocks.push(Block::Rule);
        } else if let Some(found) = ALIGNED.captures(line) {
            let pair =
                (found.get(1).map_or("", |m| m.as_str()), found.get(2).map_or("", |m| m.as_str()));
            match last {
                Some(Block::Numbers(pairs)) => pairs.push(pair),
                _ => blocks.push(Block::Numbers(vec![pair])),
            }
        } else {
            match last {
                Some(Block::Lines(lines)) => lines.push(line.trim()),
                _ => blocks.push(Block::Lines(vec![line.trim()])),
            }
        }
    }
    blocks
}

fn is_rule(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 3
        && (line.bytes().all(|byte| byte == b'=') || line.bytes().all(|byte| byte == b'-'))
}

fn show(block: &Block) -> Html {
    match block {
        Block::Lines(lines) => html! {
            table role="presentation" cellpadding="0" cellspacing="0" border="0" {
                tr { td style={ (FONT) ";color:" (TEXT) } {
                    @for (index, line) in lines.iter().enumerate() {
                        @if index > 0 { br; }
                        (linked(line))
                    }
                } }
            }
        },
        Block::Numbers(pairs) => html! {
            table role="presentation" cellpadding="0" cellspacing="0" border="0" {
                @for (label, value) in pairs {
                    tr {
                        td style={ (FONT) ";color:" (MUTED) ";padding:2px 24px 2px 0" } { (label) ":" }
                        td align="right" style={ (FONT) ";color:" (TEXT) ";padding:2px 0" } { (value) }
                    }
                }
            }
        },
        Block::Rule => html! {
            table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" {
                tr { td height="1" bgcolor=(LINE) {} }
            }
        },
    }
}

/// Addresses on the web become links. Others, such as `javascript:`, stay text.
fn linked(line: &str) -> Html {
    let mut finder = LinkFinder::new();
    finder.kinds(&[LinkKind::Url]);
    html! {
        @for span in finder.spans(line) {
            @let part = span.as_str();
            @let lower = part.to_ascii_lowercase();
            @if span.kind().is_some() && (lower.starts_with("https://") || lower.starts_with("http://")) {
                a href=(part) style={ "color:" (TEXT) } { (part) }
            } @else {
                (part)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraphs_numbers_and_rules_are_told_apart() {
        let text = "Dear Alex,\n\nYour campaign:\n  - has ended.\n\n\
                    Campaign [id1] Summer\nhttps://admin.example/c/1\n=====\n\n \
                    Banner  [id2] Top\n ------\n  Impressions (Total):     1,500\n  \
                    2026-12-16:          1,500\n  No Clicks were logged\n\nRegards,\n   Ads\n";
        assert_eq!(
            blocks(text),
            [
                Block::Lines(vec!["Dear Alex,"]),
                Block::Lines(vec!["Your campaign:", "- has ended."]),
                Block::Lines(vec!["Campaign [id1] Summer", "https://admin.example/c/1"]),
                Block::Rule,
                Block::Lines(vec!["Banner  [id2] Top"]),
                Block::Rule,
                Block::Numbers(vec![("Impressions (Total)", "1,500"), ("2026-12-16", "1,500")]),
                Block::Lines(vec!["No Clicks were logged"]),
                Block::Lines(vec!["Regards,", "Ads"]),
            ]
        );
        assert!(!is_rule("=="), "too short");
        assert!(!is_rule("=-="));
        // Within a paragraph, numbers follow on from what is above them.
        assert_eq!(
            blocks("Total:   1\nTotal:   2\n\nTotal:   3"),
            [
                Block::Numbers(vec![("Total", "1"), ("Total", "2")]),
                Block::Numbers(vec![("Total", "3")])
            ]
        );
        // One space is a sentence, not a column.
        assert_eq!(
            blocks("Your username is: alex"),
            [Block::Lines(vec!["Your username is: alex"])]
        );
    }

    #[test]
    fn the_page_shows_the_text_with_the_logo_and_escapes_it() {
        let text = "Dear <b>Alex</b>,\n\nSee https://admin.example/a?b=1&c=2 and \
                    javascript://example.com/%0aalert(1) or HTTP://shop.example/.\n\n\
                    Impressions:   1,500\n\n===\n";
        let page = render("Report: <Alex>", text);
        assert!(page.starts_with("<!DOCTYPE html>"), "{page}");
        assert!(page.contains("<title>Report: &lt;Alex&gt;</title>"));
        assert!(page.contains(r#"src="cid:logo@reoxide""#));
        assert!(page.contains("Dear &lt;b&gt;Alex&lt;/b&gt;,"), "{page}");
        let link = r#"<a href="https://admin.example/a?b=1&amp;c=2" style="color:#1b2b2a">"#;
        assert!(page.contains(link), "{page}");
        assert!(page.contains(r#"<a href="HTTP://shop.example/""#), "{page}");
        assert!(!page.contains(r#"href="javascript"#), "{page}");
        assert!(page.contains(">Impressions:</td><td align=\"right\" "), "{page}");
        assert!(page.contains(">1,500</td>"), "{page}");
        assert!(page.contains(r##"<td height="1" bgcolor="#dde3e1"></td>"##), "{page}");
        assert!(LOGO.starts_with(b"\x89PNG"));
    }
}
