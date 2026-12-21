//! Which browser and system a viewer uses, named as in the admin's lists of delivery rules.
//!
//! The user agent says it, read with uap-core's rules (`build.rs`). Chromium browsers no longer
//! put their full version or that of the system into it, but report both to the async tag when
//! asked (`Hints`).

use std::sync::LazyLock;

use regex::Regex;
use ua_parser::{os, user_agent};

/// uap-core's rules for browsers and systems. Devices are not used in rules, so their rules,
/// most of the work of starting, are left out.
struct Detector {
    browsers: user_agent::Extractor<'static>,
    systems: os::Extractor<'static>,
}

static DETECTOR: LazyLock<Detector> = LazyLock::new(|| {
    let rules = include_str!(concat!(env!("OUT_DIR"), "/regexes.json"));
    let rules: ua_parser::Regexes<'static> = serde_json::from_str(rules).expect("uap-core's rules");
    let browsers = user_agent::Builder::new().push_all(rules.user_agent_parsers);
    let systems = os::Builder::new().push_all(rules.os_parsers);
    Detector {
        browsers: browsers.expect("browser rules").build().expect("browser rules compile"),
        systems: systems.expect("system rules").build().expect("system rules compile"),
    }
});

/// Revive's detector (Sinergi's `checkChromeOs`) gives Chrome OS the version of Chrome.
static CHROME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)Chrome/([\d.]*)").expect("valid"));

/// Reads the rules now rather than at the first ad request, which would wait for it.
pub fn prepare() {
    LazyLock::force(&DETECTOR);
}

/// What a Chromium browser reports about itself to the async tag.
#[derive(Debug, Default, Clone, Copy)]
pub struct Hints<'a> {
    /// `navigator.userAgentData.platform`, such as Windows.
    pub platform: &'a str,
    /// Its `platformVersion`, such as 15.0.0 for Windows 11.
    pub platform_version: &'a str,
    /// Its `fullVersionList`, as `Google Chrome/131.0.6778.86;Chromium/131.0.6778.86`.
    pub brands: &'a str,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Client {
    pub browser: String,
    pub browser_version: String,
    pub os: String,
    pub os_version: String,
}

pub fn detect(user_agent: &str, hints: Hints) -> Client {
    let mut client = Client::default();
    if let Some(found) = DETECTOR.browsers.extract(user_agent) {
        client.browser = browser_name(&found.family).to_owned();
        let parts = [found.major, found.minor, found.patch, found.patch_minor];
        client.browser_version = joined(parts.iter().flatten());
        if let Some(full) = brand_version(&client.browser, found.major, hints.brands) {
            client.browser_version = full.to_owned();
        }
    }
    if let Some(found) = DETECTOR.systems.extract(user_agent) {
        client.os = system_name(&found.os, user_agent).to_owned();
        let parts = [&found.major, &found.minor, &found.patch, &found.patch_minor];
        client.os_version = match client.os.as_str() {
            "Chrome OS" => {
                CHROME.captures(user_agent).map_or("", |found| found.extract::<1>().1[0]).to_owned()
            }
            // Revive knows no versions of Linux.
            "Linux" => String::new(),
            _ => joined(parts.into_iter().flatten()),
        };
        if hints.platform == client.os
            && let Some(real) = platform_version(&client.os, hints.platform_version)
        {
            client.os_version = real;
        }
    }
    client
}

fn joined(parts: impl Iterator<Item = impl AsRef<str>>) -> String {
    parts.map(|part| part.as_ref().to_owned()).collect::<Vec<_>>().join(".")
}

/// The names offered in rules for uap-core's names of browsers.
fn browser_name(family: &str) -> &str {
    match family {
        "Chrome Mobile" | "Chrome Mobile iOS" => "Chrome",
        "Chrome Mobile WebView" | "Mobile Safari UI/WKWebView" => "Webview",
        "Firefox Mobile" | "Firefox iOS" => "Firefox",
        "Mobile Safari" => "Safari",
        "Edge Mobile" => "Edge",
        "Opera Mobile" | "Opera Mini" => "Opera",
        "IE" | "IE Mobile" => "Internet Explorer",
        "Google" => "Google Search App",
        "BlackBerry WebKit" => "BlackBerry",
        "Other" => "",
        family => family,
    }
}

/// The names offered in rules for uap-core's names of systems.
fn system_name<'a>(family: &'a str, user_agent: &str) -> &'a str {
    match family {
        "Mac OS X" => "macOS",
        "BlackBerry OS" | "BlackBerry Tablet OS" => "BlackBerry",
        "Windows" | "Windows Phone" | "iOS" | "Android" | "Chrome OS" => family,
        // As Revive's detector (Sinergi's `checkLinux`), every other system that says Linux is.
        _ if user_agent.to_ascii_lowercase().contains("linux") => "Linux",
        "Other" => "",
        family => family,
    }
}

/// The real version of a system that the user agent no longer tells.
fn platform_version(os: &str, version: &str) -> Option<String> {
    let numbers = numbers(version)?;
    match (os, numbers.as_slice()) {
        // How Microsoft tells the versions apart: learn.microsoft.com, "Detect Windows 11 using
        // User-Agent Client Hints".
        ("Windows", [major, ..]) if *major >= 13 => Some("11".into()),
        ("Windows", [major, ..]) if *major >= 1 => Some("10".into()),
        ("Windows", [0, 1, ..]) => Some("7".into()),
        ("Windows", [0, 2, ..]) => Some("8".into()),
        ("Windows", [0, 3, ..]) => Some("8.1".into()),
        ("macOS" | "Android", _) => Some(version.to_owned()),
        // Chrome OS reports the version of its platform, but rules compare that of Chrome.
        _ => None,
    }
}

/// The full version of the browser, if it reports one for its own name and first number.
fn brand_version<'a>(browser: &str, major: Option<&str>, brands: &'a str) -> Option<&'a str> {
    if brands.len() > 512 {
        return None;
    }
    let pairs = brands.split(';').filter_map(|pair| pair.rsplit_once('/'));
    pairs.into_iter().find_map(|(brand, version)| {
        let name = match brand.trim() {
            "Google Chrome" => "Chrome",
            "Microsoft Edge" => "Edge",
            "Opera" => "Opera",
            "Samsung Internet" => "Samsung Internet",
            "YaBrowser" => "Yandex Browser",
            _ => return None,
        };
        let first = version.split('.').next();
        (name == browser && numbers(version).is_some() && first == major).then_some(version)
    })
}

/// The parts of a version such as 15.0.0, or nothing if it is something else.
fn numbers(version: &str) -> Option<Vec<u32>> {
    if version.is_empty() || version.len() > 32 {
        return None;
    }
    version.split('.').map(|part| part.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(user_agent: &str) -> [String; 4] {
        with(user_agent, Hints::default())
    }

    fn with(user_agent: &str, hints: Hints) -> [String; 4] {
        let Client { browser, browser_version, os, os_version } = detect(user_agent, hints);
        [browser, browser_version, os, os_version]
    }

    const WINDOWS_CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
        (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

    #[test]
    fn browsers_and_systems_have_the_names_offered_in_rules() {
        let cases = [
            (WINDOWS_CHROME, ["Chrome", "131.0.0.0", "Windows", "10"]),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Mobile/15E148 Safari/604.1",
                ["Safari", "17.4", "iOS", "17.4"],
            ),
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15",
                ["Safari", "17.0", "macOS", "10.15.7"],
            ),
            (
                "Mozilla/5.0 (compatible; MSIE 10.0; Windows Phone 8.0; Trident/6.0; IEMobile/10.0; ARM; Touch; NOKIA; Lumia 920)",
                ["Internet Explorer", "10.0", "Windows Phone", "8.0"],
            ),
            (
                "Mozilla/5.0 (BlackBerry; U; BlackBerry 9900; en) AppleWebKit/534.11+ (KHTML, like Gecko) Version/7.1.0.346 Mobile Safari/534.11+",
                ["BlackBerry", "7.1.0", "BlackBerry", "7.1.0.346"],
            ),
            (
                "Mozilla/5.0 (Linux; Android 13; SM-S918B) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/23.0 Chrome/115.0.0.0 Mobile Safari/537.36",
                ["Samsung Internet", "23.0", "Android", "13"],
            ),
            ("Nothing at all", ["", "", "", ""]),
            ("", ["", "", "", ""]),
            ("curl/8.0.1", ["curl", "8.0.1", "", ""]),
        ];
        for (agent, expected) in cases {
            assert_eq!(names(agent), expected.map(str::to_owned), "{agent}");
        }
    }

    #[test]
    fn what_uap_core_calls_other_has_no_name() {
        // Its rules for systems call this crawler so, unless it says Linux.
        let petal =
            "Mozilla/5.0 (compatible;PetalBot;+https://webmaster.petalsearch.com/site/petalbot)";
        assert_eq!(names(petal)[2..], ["", ""]);
        let on_linux = "Mozilla/5.0 (Linux; Android 7.0;) AppleWebKit/537.36 (KHTML, like Gecko) Mobile Safari/537.36 (compatible; PetalBot;+https://webmaster.petalsearch.com/site/petalbot)";
        assert_eq!(names(on_linux)[2..], ["Linux", ""]);
        // None of its rules for browsers does at the moment.
        assert_eq!(browser_name("Other"), "");
    }

    #[test]
    fn each_browser_has_one_name_on_every_device() {
        let cases = [
            (
                "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
                "Chrome",
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1",
                "Chrome",
            ),
            (
                "Mozilla/5.0 (Linux; Android 10; K; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/131.0.0.0 Mobile Safari/537.36",
                "Webview",
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148",
                "Webview",
            ),
            ("Mozilla/5.0 (Android 15; Mobile; rv:133.0) Gecko/133.0 Firefox/133.0", "Firefox"),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/133.0 Mobile/15E148 Safari/605.1.15",
                "Firefox",
            ),
            (
                "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36 EdgA/131.0.0.0",
                "Edge",
            ),
            (
                "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36 OPR/86.0.0.0",
                "Opera",
            ),
            (
                "Opera/9.80 (J2ME/MIDP; Opera Mini/9.80 (S60; SymbOS; Opera Mobi/23.348; U; en) Presto/2.5.25 Version/10.54",
                "Opera",
            ),
            (
                "Mozilla/5.0 (Windows NT 6.1; WOW64; Trident/7.0; rv:11.0) like Gecko",
                "Internet Explorer",
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) GSA/300.0.598994205 Mobile/15E148 Safari/604.1",
                "Google Search App",
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 YaBrowser/24.12.0.0 Safari/537.36",
                "Yandex Browser",
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Vivaldi/7.0.3495.27",
                "Vivaldi",
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Sleipnir/6.4.10 Chrome/120.0.0.0 Safari/537.36",
                "Sleipnir",
            ),
        ];
        for (agent, browser) in cases {
            assert_eq!(names(agent)[0], browser, "{agent}");
        }
    }

    #[test]
    fn systems_have_the_versions_that_rules_compare() {
        let cases = [
            (
                "Mozilla/5.0 (Windows NT 5.1) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/49.0.2623.112 Safari/537.36",
                ["Windows", "XP"],
            ),
            ("Mozilla/5.0 (Windows NT 6.0; Trident/7.0; rv:11.0) like Gecko", ["Windows", "Vista"]),
            (
                "Mozilla/5.0 (Windows NT 6.3; Win64; x64; rv:115.0) Gecko/20100101 Firefox/115.0",
                ["Windows", "8.1"],
            ),
            (
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
                ["Linux", ""],
            ),
            (
                "Mozilla/5.0 (X11; Ubuntu; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0",
                ["Linux", ""],
            ),
            (
                "Mozilla/5.0 (Linux; Tizen 2.3; SAMSUNG SM-Z130H) AppleWebKit/537.3 (KHTML, like Gecko) Version/2.3 Mobile Safari/537.3",
                ["Linux", ""],
            ),
            (
                "Mozilla/5.0 (Mobile; LYF/F300B/LYF-F300B-001-01-15-130718-i;Android; rv:48.0) Gecko/48.0 Firefox/48.0 KAIOS/2.5",
                ["KaiOS", "2.5"],
            ),
            // As in Revive (Sinergi's `checkChromeOs`), the system has the version of Chrome.
            (
                "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                ["Chrome OS", "120.0.0.0"],
            ),
            ("Mozilla/5.0 (X11; CrOS x86_64 14541.0.0)", ["Chrome OS", ""]),
        ];
        for (agent, expected) in cases {
            assert_eq!(names(agent)[2..], expected.map(str::to_owned), "{agent}");
        }
    }

    #[test]
    fn chromium_browsers_report_what_their_user_agent_hides() {
        let hints =
            |platform, platform_version, brands| Hints { platform, platform_version, brands };
        let brands = "Google Chrome/131.0.6778.86;Chromium/131.0.6778.86;Not_A Brand/24.0.0.0";
        assert_eq!(
            with(WINDOWS_CHROME, hints("Windows", "15.0.0", brands)),
            ["Chrome", "131.0.6778.86", "Windows", "11"].map(str::to_owned)
        );
        // Chromium puts a made-up brand in the list, which may hold the characters that part it.
        let made_up = "Not;A=Brand/24.0.0.0;Not/A)Brand/8.0.0.0;Google Chrome/131.0.6778.86";
        assert_eq!(with(WINDOWS_CHROME, hints("Windows", "", made_up))[1], "131.0.6778.86");
        let windows = |version| with(WINDOWS_CHROME, hints("Windows", version, ""))[3].clone();
        assert_eq!(windows("13.0.0"), "11");
        assert_eq!(windows("10.0.0"), "10");
        assert_eq!(windows("1.0.0"), "10");
        assert_eq!(windows("0.3.0"), "8.1");
        assert_eq!(windows("0.2.0"), "8");
        assert_eq!(windows("0.1.0"), "7");
        assert_eq!(windows("0.0.0"), "10", "nothing that can be told");
        assert_eq!(windows("15.0.0 or so"), "10", "nothing that is a version");
        assert_eq!(windows(""), "10", "no version at all");
        let long = "1.".repeat(17);
        assert_eq!(windows(&long), "10", "too long to be a version");

        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
        assert_eq!(with(mac, hints("macOS", "14.6.1", ""))[3], "14.6.1");
        let android = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
        assert_eq!(with(android, hints("Android", "15.0.0", ""))[3], "15.0.0");
        let chrome_os = "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
        assert_eq!(with(chrome_os, hints("Chrome OS", "15633.69.0", ""))[3], "120.0.0.0");
        assert_eq!(with(WINDOWS_CHROME, hints("Linux", "6.5.0", ""))[3], "10", "another system");
    }

    #[test]
    fn a_browser_takes_only_its_own_full_version() {
        let brands = |brands| with(WINDOWS_CHROME, Hints { brands, ..Hints::default() })[1].clone();
        assert_eq!(brands("Chromium/131.0.6778.86;Google Chrome/131.0.6778.86"), "131.0.6778.86");
        assert_eq!(brands("Microsoft Edge/131.0.2903.70"), "131.0.0.0", "another browser");
        assert_eq!(brands("Google Chrome/130.0.6723.117"), "131.0.0.0", "another first number");
        assert_eq!(brands("Google Chrome/131.0.<b>"), "131.0.0.0", "no version");
        assert_eq!(brands("Google Chrome"), "131.0.0.0", "no version at all");
        let long = format!("{};Google Chrome/131.0.6778.86", "Brand/1;".repeat(64));
        assert_eq!(brands(&long), "131.0.0.0", "too long to look through");

        let edge = format!("{WINDOWS_CHROME} Edg/131.0.0.0");
        let full = |brands| with(&edge, Hints { brands, ..Hints::default() })[..2].to_vec();
        assert_eq!(full("Microsoft Edge/131.0.2903.70"), ["Edge", "131.0.2903.70"]);
        let others = [
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 OPR/116.0.0.0",
                "Opera/116.0.5366.71",
            ),
            (
                "Mozilla/5.0 (Linux; Android 14; SM-S928B) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/27.0 Chrome/125.0.0.0 Mobile Safari/537.36",
                "Samsung Internet/27.0.1.2",
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 YaBrowser/24.12.0.0 Safari/537.36",
                "YaBrowser/24.12.3.1",
            ),
        ];
        for (agent, brands) in others {
            let version = brands.split_once('/').unwrap().1;
            assert_eq!(with(agent, Hints { brands, ..Hints::default() })[1], version, "{agent}");
        }
    }
}
