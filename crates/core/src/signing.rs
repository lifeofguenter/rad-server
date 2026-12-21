//! Signatures on delivery URLs. They stop third parties from forging impressions and from using
//! the click endpoint as an open redirect.
//!
//! Same purpose as Revive's `OX_Delivery_Common_getClickSignature` and its logging counterpart.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// Clocks of the servers that share a secret may differ by this many seconds.
const CLOCK_SKEW: i64 = 60;

/// What a signature was issued for. A signature for one purpose is not valid for another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose<'a> {
    Impression,
    /// A click. The destination is part of the signature if the URL carries one.
    Click {
        destination: Option<&'a str>,
    },
    /// A video player event, such as `firstquartile`.
    Video {
        event: &'a str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim<'a> {
    pub purpose: Purpose<'a>,
    pub ad_id: i64,
    pub zone_id: i64,
    /// Unix time at which the URL was created.
    pub issued_at: i64,
}

#[derive(Clone)]
pub struct Signer {
    mac: Hmac<Sha256>,
}

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Signer")
    }
}

impl Signer {
    pub fn new(secret: &[u8]) -> Self {
        Self { mac: Hmac::new_from_slice(secret).expect("HMAC accepts keys of any length") }
    }

    /// With a key of its own, for tests.
    #[cfg(test)]
    pub(crate) fn random() -> Self {
        Self::new(&rand::random::<[u8; 32]>())
    }

    pub fn sign(&self, claim: &Claim) -> String {
        URL_SAFE_NO_PAD.encode(self.compute(claim).finalize().into_bytes())
    }

    /// `validity` is the number of seconds a URL may be used; 0 means forever.
    pub fn verify(&self, claim: &Claim, signature: &str, validity: u32, now: i64) -> bool {
        let Ok(signature) = URL_SAFE_NO_PAD.decode(signature) else {
            return false;
        };
        if self.compute(claim).verify_slice(&signature).is_err() {
            return false;
        }
        let age = now.saturating_sub(claim.issued_at);
        validity == 0 || (-CLOCK_SKEW..=i64::from(validity)).contains(&age)
    }

    fn compute(&self, claim: &Claim) -> Hmac<Sha256> {
        let mut mac = self.mac.clone();
        let (tag, detail) = match claim.purpose {
            Purpose::Impression => (1u8, ""),
            Purpose::Click { destination: None } => (2, ""),
            Purpose::Click { destination: Some(url) } => (3, url),
            Purpose::Video { event } => (4, event),
        };
        // Fixed-width fields come first, so the variable one cannot shift their meaning.
        mac.update(&[tag]);
        mac.update(&claim.ad_id.to_be_bytes());
        mac.update(&claim.zone_id.to_be_bytes());
        mac.update(&claim.issued_at.to_be_bytes());
        mac.update(detail.as_bytes());
        mac
    }
}

/// Whether this is an absolute web address, without anything that could end a header early.
pub fn is_web_address(url: &str) -> bool {
    !url.chars().any(char::is_control)
        && url::Url::parse(url).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some_and(|h| !h.is_empty())
        })
}

/// Whether a click may be redirected to this URL: to the web, a phone number or an app, but to
/// nothing a browser would run or open by itself. Same as Revive's `MAX_redirect`, but stricter.
pub fn is_safe_destination(url: &str) -> bool {
    const REFUSED: [&str; 9] = [
        "javascript",
        "data",
        "vbscript",
        "blob",
        "file",
        "filesystem",
        "about",
        "view-source",
        "ftp",
    ];
    // Web addresses pass too: the url crate refuses http(s) without a host, so each one that
    // parses is one `is_web_address` accepts.
    !url.chars().any(char::is_control)
        && url::Url::parse(url).is_ok_and(|url| !REFUSED.contains(&url.scheme()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn click(destination: Option<&str>) -> Claim<'_> {
        Claim { purpose: Purpose::Click { destination }, ad_id: 5, zone_id: 7, issued_at: NOW }
    }

    #[test]
    fn accepts_only_exactly_what_was_signed() {
        let signer = Signer::random();
        let claim = click(Some("https://example.com/"));
        let signature = signer.sign(&claim);
        let valid = |claim: &Claim| signer.verify(claim, &signature, 0, NOW);

        assert!(valid(&claim));
        assert!(!valid(&click(Some("https://evil.example/"))));
        assert!(!valid(&click(None)));
        assert!(!valid(&Claim { ad_id: 6, ..claim }));
        assert!(!valid(&Claim { zone_id: 8, ..claim }));
        assert!(!valid(&Claim { issued_at: NOW + 1, ..claim }));
        assert!(!valid(&Claim { purpose: Purpose::Impression, ..claim }));
        assert!(!Signer::random().verify(&claim, &signature, 0, NOW));
        assert!(!signer.verify(&claim, "", 0, NOW));
        assert!(!signer.verify(&claim, &signature[..10], 0, NOW));
    }

    #[test]
    fn urls_expire_when_a_validity_is_set() {
        let signer = Signer::random();
        let claim = click(None);
        let signature = signer.sign(&claim);
        assert!(signer.verify(&claim, &signature, 60, NOW + 60));
        assert!(!signer.verify(&claim, &signature, 60, NOW + 61));
        assert!(signer.verify(&claim, &signature, 60, NOW - 60));
        assert!(!signer.verify(&claim, &signature, 60, NOW - 61));
        assert!(signer.verify(&claim, &signature, 0, NOW + 1_000_000));
    }

    #[test]
    fn signers_do_not_show_their_secret() {
        assert_eq!(format!("{:?}", Signer::random()), "Signer");
    }

    #[test]
    fn clicks_lead_to_the_web_and_to_apps_but_run_nothing() {
        let kind = |url: &str| (is_web_address(url), is_safe_destination(url));
        for url in [
            "http://example.com",
            "https://example.com/a?b=c#d",
            "HTTP://EXAMPLE.COM",
            "http:example.com",
            "https:///example.com",
            "http://[::1]:8080/",
        ] {
            assert_eq!(kind(url), (true, true), "{url}");
        }
        for url in ["tel:+4612345678", "mailto:shop@example.com?subject=Hello", "myapp://offer/5"] {
            assert_eq!(kind(url), (false, true), "{url}");
        }
        for url in [
            "",
            "/relative",
            "//example.com",
            "http://",
            "https:",
            "http:///",
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            " javascript:alert(1)",
            "java\tscript:alert(1)",
            "data:text/html,x",
            "blob:https://example.com/1",
            "view-source:https://example.com",
            "file:///etc/passwd",
            "ftp://example.com/",
            "https://example.com/\r\nSet-Cookie: a=b",
            "tel:1\r\nSet-Cookie: a=b",
        ] {
            assert_eq!(kind(url), (false, false), "{url:?}");
        }
    }
}
