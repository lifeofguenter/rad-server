//! What a tag asks for: zones, or ads picked directly by id, size or keyword.
//!
//! Rules from Revive's `MAX_adSelect` and `OA_Dal_Delivery_buildQuery`.

use crate::model::{Ad, Creative};

/// One of the alternatives of a request. They are tried in order until one has an ad.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Zone(i64),
    Direct(Query),
}

/// Groups are alternatives; all terms of a group must hold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    groups: Vec<Vec<Term>>,
}

#[derive(Debug, Clone, PartialEq)]
struct Term {
    negate: bool,
    test: Test,
}

#[derive(Debug, Clone, PartialEq)]
enum Test {
    Size(i32, i32),
    Width(i32, i32),
    Height(i32, i32),
    Ad(i64),
    Campaign(i64),
    Format(String),
    Html,
    Text,
    /// Lower case, with a space on both sides.
    Keyword(String),
}

/// More than any tag needs. Anybody can send requests, and each alternative is tried on all ads.
const MAX_LENGTH: usize = 1000;
const MAX_ALTERNATIVES: usize = 20;
const MAX_PATH: usize = 10;
const MAX_TERMS: usize = 50;

/// Ads with this keyword are the last resort for requests that only name keywords.
const GLOBAL_KEYWORD: &str = "global";

/// Reads a request such as `zone:5|468x60,+sports`. Alternatives are separated by `|`. `a/b@c`
/// asks for ads with the keywords a, b and c, then for ads with a and c.
pub fn parse(what: &str) -> Vec<Part> {
    if what.len() > MAX_LENGTH {
        return Vec::new();
    }
    let mut alternatives = Vec::new();
    for part in what.split('|').take(MAX_ALTERNATIVES) {
        let (path, common) = part.split_once('@').unwrap_or((part, ""));
        if part.starts_with("zone:") || !path.contains('/') || path.starts_with('/') {
            alternatives.push(part.to_owned());
            continue;
        }
        let names: Vec<&str> = path.split('/').take(MAX_PATH).collect();
        for length in (1..=names.len()).rev() {
            let mut terms = names[..length].to_vec();
            terms.extend((!common.is_empty()).then_some(common));
            alternatives.push(terms.join(",+"));
        }
    }
    alternatives.truncate(MAX_ALTERNATIVES);
    let last = alternatives.len() - 1;
    let parts = alternatives.iter().enumerate().filter(|(_, part)| !part.is_empty());
    parts
        .filter_map(|(i, part)| match part.strip_prefix("zone:") {
            Some(id) => id.trim().parse().ok().filter(|id| *id > 0).map(Part::Zone),
            None => Some(Part::Direct(Query::parse(part, i == last))),
        })
        .collect()
}

impl Query {
    pub fn parse(part: &str, is_last: bool) -> Self {
        let mut groups: Vec<Vec<Term>> = Vec::new();
        let mut only_keywords = true;
        for term in part.split(',').take(MAX_TERMS) {
            let (joined, negate, term) = match term.as_bytes().first() {
                Some(b'+' | b'_') => (true, false, &term[1..]),
                Some(b'-') => (true, true, &term[1..]),
                _ => (false, false, term),
            };
            let term = term.trim();
            if term.is_empty() {
                continue;
            }
            let test = Test::parse(term);
            only_keywords &= matches!(test, Test::Keyword(_));
            let term = Term { negate, test };
            match groups.last_mut() {
                Some(group) if joined => group.push(term),
                _ => groups.push(vec![term]),
            }
        }
        if is_last && only_keywords {
            groups.push(vec![Term { negate: false, test: Test::parse(GLOBAL_KEYWORD) }]);
        }
        Self { groups }
    }

    pub fn matches(&self, ad: &Ad) -> bool {
        self.groups
            .iter()
            .any(|group| group.iter().all(|term| term.test.matches(ad) != term.negate))
    }
}

impl Test {
    fn parse(term: &str) -> Self {
        Self::parse_known(term)
            .unwrap_or_else(|| Self::Keyword(format!(" {} ", term.to_lowercase())))
    }

    fn parse_known(term: &str) -> Option<Self> {
        match term {
            "html" => return Some(Self::Html),
            "textad" => return Some(Self::Text),
            _ => {}
        }
        if let Some(format) = term.strip_prefix("format:") {
            let format = format.trim().to_lowercase();
            return Some(Self::Format(if format == "jpeg" { "jpg".into() } else { format }));
        }
        if let Some(range) = term.strip_prefix("width:") {
            return range_of(range).map(|(min, max)| Self::Width(min, max));
        }
        if let Some(range) = term.strip_prefix("height:") {
            return range_of(range).map(|(min, max)| Self::Height(min, max));
        }
        if let Some((width, height)) = term.strip_prefix("size:").unwrap_or(term).split_once('x')
            && let (Some(width), Some(height)) = (digits(width), digits(height))
        {
            return Some(Self::Size(width, height));
        }
        let (name, id) = term.split_once(':').unwrap_or(("bannerid", term));
        let id = i64::from(digits(id)?);
        match name {
            "bannerid" | "adid" | "ad_id" => Some(Self::Ad(id)),
            "clientid" | "campaignid" | "placementid" | "placement_id" => Some(Self::Campaign(id)),
            _ => None,
        }
    }

    fn matches(&self, ad: &Ad) -> bool {
        match self {
            Self::Size(width, height) => ad.width == *width && ad.height == *height,
            Self::Width(min, max) => (*min..=*max).contains(&ad.width),
            Self::Height(min, max) => (*min..=*max).contains(&ad.height),
            Self::Ad(id) => ad.id == *id,
            Self::Campaign(id) => ad.campaign_id == *id,
            Self::Format(format) => ad.format == *format,
            Self::Html => matches!(ad.creative, Creative::Html(_)),
            Self::Text => ad.creative == Creative::Text,
            Self::Keyword(keyword) => ad.keywords.contains(keyword.as_str()),
        }
    }
}

/// Plain digits only: no sign, no spaces.
fn digits(value: &str) -> Option<i32> {
    value.bytes().all(|b| b.is_ascii_digit()).then(|| value.parse().ok()).flatten()
}

/// `300`, `300-`, `-728` or `300-728`.
fn range_of(value: &str) -> Option<(i32, i32)> {
    let Some((min, max)) = value.split_once('-') else {
        return digits(value).map(|exact| (exact, exact));
    };
    let bound = |value: &str, open: i32| {
        if value.is_empty() { Some(open) } else { digits(value) }
    };
    Some((bound(min, 1)?, bound(max, i32::MAX)?))
}

/// Keywords in the form `Query` compares with.
pub fn normalise_keywords(keywords: &str) -> String {
    let mut normalised = String::from(" ");
    for keyword in keywords.split([' ', ',']).filter(|keyword| !keyword.is_empty()) {
        normalised.push_str(&keyword.to_lowercase());
        normalised.push(' ');
    }
    normalised
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endless_requests_are_not_worked_through() {
        assert!(parse(&"a/".repeat(600)).is_empty(), "nobody asks for that");
        assert!(parse("a/b/c/d/e/f/g/h/i/j/k/l/m/n").len() <= 10);
        assert!(parse(&"zone:5|".repeat(100)).len() <= 20);
        let keyword = |word: &str| vec![Term { negate: false, test: Test::Keyword(word.into()) }];
        let mut groups = vec![keyword(" x "); MAX_TERMS];
        groups.push(keyword(" global "));
        assert_eq!(
            parse(&"x,".repeat(300)),
            [Part::Direct(Query { groups })],
            "with the last resort"
        );
        assert_eq!(parse("sports/football@468x60").len(), 2);
    }

    fn ad(width: i32, height: i32, format: &str) -> Ad {
        Ad { width, height, format: format.into(), ..crate::model::test_ad(1, Creative::Text) }
    }

    fn finds(what: &str, ad: &Ad) -> bool {
        Query::parse(what, false).matches(ad)
    }

    #[test]
    fn heights_and_formats_narrow_down_direct_requests() {
        let banner = ad(468, 60, "jpg");
        assert!(finds("height:60", &banner));
        assert!(finds("height:50-70", &banner));
        assert!(!finds("height:61-", &banner));
        assert!(finds("format:JPEG", &banner), "jpeg is the same format as jpg");
        assert!(!finds("format:png", &banner));
    }

    #[test]
    fn empty_terms_are_skipped() {
        assert_eq!(Query::parse("468x60,, ,+", false), Query::parse("468x60", false));
        assert!(finds("468x60,,", &ad(468, 60, "")));
    }

    #[test]
    fn unknown_names_are_keywords() {
        let mut tagged = ad(468, 60, "");
        tagged.keywords = normalise_keywords("color:5");
        assert!(finds("color:5", &tagged));
        assert!(!finds("color:5", &ad(468, 60, "")));
    }

    #[test]
    fn a_leading_slash_is_no_keyword_path() {
        assert_eq!(parse("/sports/cars"), [Part::Direct(Query::parse("/sports/cars", true))]);
        assert_eq!(parse("sports/cars").len(), 2);
    }
}
