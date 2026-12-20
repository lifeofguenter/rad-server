//! Who is asking, and from which page.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, LazyLock};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::header::{ACCEPT_LANGUAGE, ORIGIN, REFERER, USER_AGENT};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use chrono::{DateTime, Utc};
use ipnet::IpNet;
use regex::Regex;
use reoxide_core::targeting::Facts;
use url::form_urlencoded;
use woothee::parser::Parser;

use super::viewer::ViewerCookies;
use crate::app::App;
use crate::catalog::Snapshot;
use crate::settings::Logging;

const FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");

/// Revive's detector (Sinergi's `checkChromeOs`) gives Chrome OS the version of Chrome.
static CHROME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)Chrome/([\d.]*)").expect("valid"));

pub struct Visitor {
    pub now: DateTime<Utc>,
    pub snapshot: Arc<Snapshot>,
    /// Without its last part if the settings ask for that.
    pub ip: IpAddr,
    pub host: String,
    pub user_agent: String,
    pub language: String,
    /// Origin of a script's request.
    pub origin: Option<HeaderValue>,
    pub params: HashMap<String, String>,
    /// The page the tag is on.
    pub page_url: String,
    pub referrer: String,
    pub source: String,
    pub cookies: ViewerCookies,
    /// Whether events of this visitor belong in the statistics.
    pub counts: bool,
}

impl FromRequestParts<Arc<App>> for Visitor {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Infallible> {
        let snapshot = app.snapshot.load_full();
        let logging = &snapshot.settings.logging;
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|info| info.0.ip());
        let peer = peer.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        let ip = client_ip(&parts.headers, peer, &app.options.trusted_proxies);
        let host =
            if logging.reverse_lookup { app.host_names.lookup(ip).await } else { String::new() };
        let header = |name: HeaderName| {
            let value = parts.headers.get(name).and_then(|value| value.to_str().ok());
            value.unwrap_or_default().to_owned()
        };
        let mut params = HashMap::new();
        for (name, value) in form_urlencoded::parse(parts.uri.query().unwrap_or("").as_bytes()) {
            params.insert(name.into_owned(), value.into_owned());
        }
        let param = |name: &str| params.get(name).cloned().unwrap_or_default();
        let user_agent = header(USER_AGENT);
        let page_url = Some(param("loc")).filter(|url| !url.is_empty());
        Ok(Self {
            now: Utc::now(),
            counts: counts(logging, ip, &host, &user_agent),
            ip: if logging.anonymise_ip { anonymise(ip) } else { ip },
            host,
            language: header(ACCEPT_LANGUAGE),
            origin: parts.headers.get(ORIGIN).cloned(),
            page_url: page_url.unwrap_or_else(|| header(REFERER)),
            referrer: param("referer"),
            source: param("source").trim().to_owned(),
            cookies: ViewerCookies::read(&parts.headers, &snapshot.settings.cookies),
            user_agent,
            params,
            snapshot,
        })
    }
}

impl Visitor {
    pub fn param(&self, name: &str) -> &str {
        self.params.get(name).map_or("", String::as_str)
    }

    pub fn id(&self, name: &str) -> Option<i64> {
        self.param(name).parse().ok().filter(|id| *id >= 0)
    }

    pub fn flag(&self, name: &str) -> bool {
        !matches!(self.param(name), "" | "0")
    }

    pub fn interval_start(&self) -> i64 {
        self.snapshot.settings.priority.interval().bounds(self.now).start.timestamp()
    }

    /// Facts for delivery rules. Collecting them takes a while, so only do it if there are rules.
    pub fn facts(&self, app: &App) -> Facts {
        let (browser, os) = client(&self.user_agent);
        Facts {
            now: self.now,
            ip: Some(self.ip),
            host: self.host.clone(),
            user_agent: self.user_agent.clone(),
            browser: browser.0,
            browser_version: browser.1,
            os: os.0,
            os_version: os.1,
            language: self.language.clone(),
            page_url: self.page_url.clone(),
            referrer: self.referrer.clone(),
            source: self.source.clone(),
            params: self.params.clone(),
            geo: app.geo.load().lookup(self.ip),
        }
    }
}

/// The last address in the chain of proxies that is not one of ours. Anything before it may have
/// been made up by the viewer.
pub fn client_ip(headers: &HeaderMap, peer: IpAddr, trusted: &[IpNet]) -> IpAddr {
    let is_trusted = |ip: &IpAddr| trusted.iter().any(|network| network.contains(ip));
    let mut client = peer.to_canonical();
    if !is_trusted(&client) {
        return client;
    }
    let hops: Vec<&str> = headers
        .get_all(FORWARDED_FOR)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .collect();
    for hop in hops.into_iter().rev() {
        let Some(ip) = parse_hop(hop.trim()) else { break };
        client = ip;
        if !is_trusted(&client) {
            break;
        }
    }
    client
}

/// Some proxies add the port.
fn parse_hop(hop: &str) -> Option<IpAddr> {
    let ip = hop.parse::<IpAddr>().ok();
    ip.or_else(|| hop.parse::<SocketAddr>().ok().map(|address| address.ip()))
        .map(|ip| ip.to_canonical())
}

fn anonymise(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            Ipv4Addr::new(a, b, c, 0).into()
        }
        IpAddr::V6(ip) => {
            let [a, b, c, ..] = ip.segments();
            Ipv6Addr::new(a, b, c, 0, 0, 0, 0, 0).into()
        }
    }
}

fn counts(logging: &Logging, ip: IpAddr, host: &str, user_agent: &str) -> bool {
    let user_agent = user_agent.to_lowercase();
    let is_listed = |list: &[String]| {
        list.iter().any(|part| !part.is_empty() && user_agent.contains(&part.to_lowercase()))
    };
    let ip = ip.to_string();
    let is_ignored = |pattern: &String| {
        matches_host(pattern, &ip) || (!host.is_empty() && matches_host(pattern, host))
    };
    (logging.only_user_agents.is_empty() || is_listed(&logging.only_user_agents))
        && !is_listed(&logging.ignore_user_agents)
        && !logging.ignore_hosts.iter().any(is_ignored)
}

/// `*` stands for one or more characters between dots, as in `crawl-*.example.com`.
fn matches_host(pattern: &str, host: &str) -> bool {
    let (pattern, host) = (pattern.trim().to_lowercase(), host.to_lowercase());
    let (pattern, host) = (pattern.split('.'), host.split('.'));
    pattern.clone().count() == host.clone().count()
        && pattern.zip(host).all(|(pattern, part)| matches_part(pattern, part))
}

fn matches_part(pattern: &str, part: &str) -> bool {
    let Some((start, pattern)) = pattern.split_once('*') else { return pattern == part };
    let Some(part) = part.strip_prefix(start) else { return false };
    let ends = part.char_indices().map(|(at, character)| at + character.len_utf8());
    ends.into_iter().any(|end| matches_part(pattern, &part[end..]))
}

type NameAndVersion = (String, String);

/// Browser and operating system, named as in the admin's lists.
fn client(user_agent: &str) -> (NameAndVersion, NameAndVersion) {
    let Some(client) = Parser::new().parse(user_agent) else { return Default::default() };
    let known = |value: &str| if value == "UNKNOWN" { String::new() } else { value.to_owned() };
    let os = match client.os {
        os if os.starts_with("Windows Phone") => "Windows Phone",
        os if os.starts_with("Windows") => "Windows",
        os if os.starts_with("BlackBerry") => "BlackBerry",
        "Mac OSX" | "Mac OS Classic" => "macOS",
        "iPhone" | "iPad" | "iPod" | "iOS" => "iOS",
        "ChromeOS" => "Chrome OS",
        os => os,
    };
    let os_version = match os {
        "Chrome OS" => CHROME.captures(user_agent).map_or("", |found| found.extract::<1>().1[0]),
        _ => client.os_version.trim_start_matches("NT "),
    };
    let name = if client.name == "SamsungBrowser" { "Samsung Internet" } else { client.name };
    ((known(name), known(client.version)), (known(os), known(os_version)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(value: &str) -> IpAddr {
        value.parse().unwrap()
    }

    #[test]
    fn only_trusted_proxies_can_name_the_viewer() {
        let trusted = ["10.0.0.0/8".parse().unwrap()];
        let client = |peer: &str, forwarded: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(FORWARDED_FOR, HeaderValue::from_static(forwarded));
            client_ip(&headers, ip(peer), &trusted).to_string()
        };
        assert_eq!(client("10.0.0.1", "203.0.113.9"), "203.0.113.9");
        assert_eq!(client("10.0.0.1", "1.1.1.1, 203.0.113.9, 10.0.0.7"), "203.0.113.9");
        assert_eq!(client("10.0.0.1", "203.0.113.9:4711"), "203.0.113.9");
        assert_eq!(client("10.0.0.1", "nonsense"), "10.0.0.1");
        assert_eq!(client("198.51.100.1", "203.0.113.9"), "198.51.100.1");
        assert_eq!(client("::ffff:10.0.0.1", "2001:db8::1"), "2001:db8::1");
    }

    #[test]
    fn addresses_lose_their_last_part() {
        assert_eq!(anonymise(ip("203.0.113.9")), ip("203.0.113.0"));
        assert_eq!(anonymise(ip("2001:db8:1:2:3:4:5:6")), ip("2001:db8:1::"));
    }

    #[test]
    fn unwanted_visitors_are_not_counted() {
        let is_counted = |logging: &Logging, address: &str, host: &str, agent: &str| {
            counts(logging, ip(address), host, agent)
        };
        let logging = Logging {
            ignore_hosts: ["192.0.2.*", "*.corp.example", "2001:db8::1", "crawl-*-*x.Bot.example"]
                .map(str::to_owned)
                .to_vec(),
            ignore_user_agents: vec!["bot".into()],
            ..Logging::default()
        };
        assert!(is_counted(&logging, "203.0.113.9", "", "Mozilla/5.0"));
        assert!(!is_counted(&logging, "192.0.2.77", "", "Mozilla/5.0"));
        assert!(!is_counted(&logging, "2001:db8::1", "", "Mozilla/5.0"));
        assert!(!is_counted(&logging, "203.0.113.9", "pc7.corp.example", "Mozilla/5.0"));
        assert!(is_counted(&logging, "203.0.113.9", "a.pc7.corp.example", "Mozilla/5.0"));
        assert!(!is_counted(&logging, "203.0.113.9", "crawl-66-249x.bot.example", "Mozilla/5.0"));
        for host in ["crawl-66.bot.example", "crawl-66-249.bot.example", "crawl--x.bot.example"] {
            assert!(is_counted(&logging, "203.0.113.9", host, "Mozilla/5.0"), "{host}");
        }
        assert!(!is_counted(&logging, "203.0.113.9", "", "GoogleBot/2.1"));
        let only = Logging { only_user_agents: vec!["mozilla".into()], ..Logging::default() };
        assert!(is_counted(&only, "203.0.113.9", "", "Mozilla/5.0"));
        assert!(!is_counted(&only, "203.0.113.9", "", "curl/8"));
    }

    #[test]
    fn an_empty_entry_matches_no_user_agent() {
        let empty = || vec![String::new(), "mozilla".into()];
        let only = Logging { only_user_agents: empty(), ..Logging::default() };
        assert!(is_counted_agent(&only, "Mozilla/5.0"));
        assert!(!is_counted_agent(&only, "curl/8"));
        let ignored = Logging { ignore_user_agents: empty(), ..Logging::default() };
        assert!(is_counted_agent(&ignored, "curl/8"));
        assert!(!is_counted_agent(&ignored, "Mozilla/5.0"));
    }

    fn is_counted_agent(logging: &Logging, agent: &str) -> bool {
        counts(logging, ip("203.0.113.9"), "", agent)
    }

    #[test]
    fn phones_and_other_systems_have_the_names_offered_in_rules() {
        let names = |agent: &str| {
            let (browser, os) = client(agent);
            [browser.0, browser.1, os.0, os.1]
        };
        assert_eq!(
            names(
                "Mozilla/5.0 (compatible; MSIE 10.0; Windows Phone 8.0; Trident/6.0; IEMobile/10.0; ARM; Touch; NOKIA; Lumia 920)"
            ),
            ["Internet Explorer", "10.0", "Windows Phone", "8.0"]
        );
        assert_eq!(
            names(
                "Mozilla/5.0 (BlackBerry; U; BlackBerry 9900; en) AppleWebKit/534.11+ (KHTML, like Gecko) Version/7.1.0.346 Mobile Safari/534.11+"
            ),
            ["Safari", "7.1.0.346", "BlackBerry", ""]
        );
        assert_eq!(
            names(
                "Mozilla/5.0 (Linux; Android 13; SM-S918B) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/23.0 Chrome/115.0.0.0 Mobile Safari/537.36"
            ),
            ["Samsung Internet", "23.0", "Android", "13"]
        );
        let chrome_os = names(
            "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
        );
        // As in Revive (Sinergi's `checkChromeOs`), the system has the version of Chrome.
        assert_eq!(chrome_os, ["Chrome", "120.0.0.0", "Chrome OS", "120.0.0.0"]);
        assert_eq!(names("Mozilla/5.0 (X11; CrOS x86_64 14541.0.0)")[2..], ["Chrome OS", ""]);
        assert_eq!(names("Nothing at all"), ["", "", "", ""].map(str::to_owned));
    }

    #[test]
    fn browsers_and_systems_have_the_names_offered_in_rules() {
        let names = |agent: &str| {
            let (browser, os) = client(agent);
            (browser.0, browser.1, os.0, os.1)
        };
        let expected = |values: [&str; 4]| {
            let [a, b, c, d] = values.map(str::to_owned);
            (a, b, c, d)
        };
        assert_eq!(
            names(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36"
            ),
            expected(["Chrome", "120.0.0.0", "Windows", "10.0"])
        );
        assert_eq!(
            names(
                "Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Mobile/15E148 Safari/604.1"
            ),
            expected(["Safari", "17.4", "iOS", "17.4"])
        );
        assert_eq!(
            names(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15"
            ),
            expected(["Safari", "17.0", "macOS", "10.15.7"])
        );
        assert_eq!(names(""), expected(["", "", "", ""]));
    }
}
