//! Delivery rules: which requests an ad may be shown for.
//!
//! Semantics from Revive's `limitations.delivery.php` and the `MAX_check*` functions of its
//! delivery limitation plugins. Revive differs in these cases, where it does not do what its own
//! admin promises:
//!
//! - "Version is not" always matches in Revive. Here it compares versions.
//! - Versions are compared as decimals in Revive, so 10.9 is newer than 10.15. Here they are
//!   compared part by part.
//! - Regular expressions are lowercased in Revive, which turns `\D` into `\d`. Here they are kept
//!   and matched ignoring case.
//! - The registrable domain list matches any hostname with the same ending in Revive, so
//!   `example.com` also admits `notexample.com`. Here the registrable domain has to be equal.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use chrono_tz::Tz;
use ipnet::IpNet;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// One delivery rule, as stored and as exchanged with the admin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Rule {
    /// How the rule joins the ones before it. Ignored on the first rule. `and` binds tighter
    /// than `or`.
    pub logical: Logical,
    #[serde(flatten)]
    pub condition: Condition,
}

impl Rule {
    /// The rule sets it refers to.
    pub fn rule_sets(&self) -> &[i64] {
        match &self.condition {
            Condition::RuleSet { ids, .. } => ids,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Logical {
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TextOp {
    Is,
    IsNot,
    Contains,
    NotContains,
    Matches,
    NotMatches,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SetOp {
    AnyOf,
    NoneOf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RuleSetOp {
    AllOf,
    AnyOf,
    NoneOf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AreaOp {
    Within,
    Outside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl Comparison {
    fn holds(self, ordering: Ordering) -> bool {
        match self {
            Self::Equal => ordering.is_eq(),
            Self::NotEqual => ordering.is_ne(),
            Self::Less => ordering.is_lt(),
            Self::LessOrEqual => ordering.is_le(),
            Self::Greater => ordering.is_gt(),
            Self::GreaterOrEqual => ordering.is_ge(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
#[ts(export)]
pub enum VariableOp {
    Text(TextOp),
    Number(Comparison),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum Condition {
    /// `op` is empty for "any version".
    Browser {
        name: String,
        op: Option<Comparison>,
        #[serde(default)]
        version: String,
    },
    Os {
        name: String,
        op: Option<Comparison>,
        #[serde(default)]
        version: String,
    },
    /// Reverse DNS name of the viewer's address.
    ClientDomain {
        op: TextOp,
        value: String,
    },
    /// Address, address with `*` parts, or network in CIDR or netmask notation.
    Ip {
        op: AreaOp,
        value: String,
    },
    Language {
        op: SetOp,
        values: Vec<String>,
    },
    UserAgent {
        op: TextOp,
        value: String,
    },

    Continent {
        op: SetOp,
        values: Vec<String>,
    },
    Country {
        op: SetOp,
        values: Vec<String>,
    },
    /// ISO 3166-2 code without the country part.
    Subdivision1 {
        op: SetOp,
        country: String,
        values: Vec<String>,
    },
    Subdivision2 {
        op: SetOp,
        country: String,
        values: Vec<String>,
    },
    /// `country` may be empty.
    City {
        op: SetOp,
        #[serde(default)]
        country: String,
        values: Vec<String>,
    },
    PostalCode {
        op: TextOp,
        value: String,
    },
    LatLong {
        op: AreaOp,
        south: f64,
        north: f64,
        west: f64,
        east: f64,
    },
    UsMetro {
        op: SetOp,
        values: Vec<String>,
    },
    Organisation {
        op: TextOp,
        value: String,
    },
    ConnectionType {
        op: SetOp,
        values: Vec<String>,
    },

    RuleSet {
        op: RuleSetOp,
        ids: Vec<i64>,
    },
    Hostname {
        op: SetOp,
        values: Vec<String>,
    },
    RegistrableDomain {
        op: SetOp,
        values: Vec<String>,
    },
    PageUrl {
        op: TextOp,
        value: String,
    },
    Referrer {
        op: TextOp,
        value: String,
    },
    Source {
        op: TextOp,
        value: String,
    },
    Variable {
        name: String,
        op: VariableOp,
        value: String,
    },

    Date {
        op: Comparison,
        date: NaiveDate,
        #[ts(type = "string")]
        timezone: Tz,
    },
    /// 0 is Sunday.
    Day {
        op: SetOp,
        values: Vec<u8>,
        #[ts(type = "string")]
        timezone: Tz,
    },
    Hour {
        op: SetOp,
        values: Vec<u8>,
        #[ts(type = "string")]
        timezone: Tz,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuleError {
    #[error("not a valid regular expression")]
    Regex,
    #[error("not a valid IP address or network")]
    Ip,
    #[error("version must be a number")]
    Version,
    #[error("not a valid hostname: {0}")]
    Hostname(String),
    #[error("not a valid area")]
    Area,
    #[error("value must be a number")]
    Number,
    #[error("name is missing")]
    MissingName,
    #[error("value out of range: {0}")]
    OutOfRange(u8),
    #[error("rule set {0} is missing or cannot be used")]
    RuleSet(i64),
}

/// What is known about the viewer and the page. Unknown facts are empty.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub now: DateTime<Utc>,
    pub ip: Option<IpAddr>,
    pub host: String,
    pub user_agent: String,
    pub browser: String,
    pub browser_version: String,
    pub os: String,
    pub os_version: String,
    /// The `Accept-Language` header.
    pub language: String,
    pub page_url: String,
    pub referrer: String,
    pub source: String,
    /// Request parameters, for rules on variables passed by the page.
    pub params: HashMap<String, String>,
    pub geo: Geo,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Geo {
    pub continent: String,
    pub country: String,
    pub subdivision_1: String,
    pub subdivision_2: String,
    pub city: String,
    pub postal_code: String,
    pub position: Option<(f64, f64)>,
    pub us_metro: String,
    pub organisation: String,
    pub connection_type: String,
}

/// Rules prepared for evaluation. Groups are alternatives; all conditions in a group must hold.
#[derive(Debug, Clone, Default)]
pub struct Targeting {
    groups: Vec<Vec<Check>>,
}

impl Targeting {
    /// `rule_set` looks up rule sets referred to by id. Rules are useless without them: leaving one
    /// out would show the ad to everybody it was meant to keep out.
    pub fn new(
        rules: &[Rule],
        rule_set: impl Fn(i64) -> Option<Arc<Targeting>>,
    ) -> Result<Self, RuleError> {
        let mut groups: Vec<Vec<Check>> = Vec::new();
        for rule in rules {
            let check = Check::new(&rule.condition, &rule_set)?;
            match groups.last_mut() {
                Some(group) if rule.logical == Logical::And => group.push(check),
                _ => groups.push(vec![check]),
            }
        }
        Ok(Self { groups })
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn matches(&self, facts: &Facts) -> bool {
        self.any_group(|check| check.matches(facts))
    }

    /// Whether the ad could be shown to anyone at this time, going by date, day and hour only.
    pub fn open_at(&self, time: DateTime<Utc>) -> bool {
        self.matches_time(time, true)
    }

    /// Goes by time only. `others` is what the conditions about anything else come to.
    fn matches_time(&self, time: DateTime<Utc>, others: bool) -> bool {
        self.any_group(|check| match check {
            Check::RuleSets(_, sets) if sets.is_empty() => true,
            Check::RuleSets(RuleSetOp::AllOf, sets) => {
                sets.iter().all(|set| set.matches_time(time, others))
            }
            Check::RuleSets(RuleSetOp::AnyOf, sets) => {
                sets.iter().any(|set| set.matches_time(time, others))
            }
            // What might match is the opposite of what is certain to.
            Check::RuleSets(RuleSetOp::NoneOf, sets) => {
                !sets.iter().any(|set| set.matches_time(time, !others))
            }
            check => check.time_matches(time).unwrap_or(others),
        })
    }

    pub fn has_schedule(&self) -> bool {
        let now = DateTime::UNIX_EPOCH;
        self.groups.iter().flatten().any(|check| match check {
            Check::RuleSets(_, sets) => sets.iter().any(|set| set.has_schedule()),
            check => check.time_matches(now).is_some(),
        })
    }

    fn any_group(&self, test: impl Fn(&Check) -> bool) -> bool {
        self.groups.is_empty() || self.groups.iter().any(|group| group.iter().all(&test))
    }
}

#[derive(Debug, Clone)]
enum Check {
    Text(Field, Text),
    Member(Field, Members),
    InCountry(String, Field, Members),
    Version { name: Field, expected: String, version: Field, test: Option<(Comparison, Vec<u32>)> },
    Suffix(Text),
    Ip { network: IpMatch, inside: bool },
    Language(Members),
    Area { inside: bool, south: f64, north: f64, west: f64, east: f64 },
    RuleSets(RuleSetOp, Vec<Arc<Targeting>>),
    Hostname(Members),
    RegistrableDomain(Members),
    VariableText(String, Text),
    VariableNumber(String, Comparison, f64),
    Date(Comparison, NaiveDate, Tz),
    Day(SetOp, Vec<u8>, Tz),
    Hour(SetOp, Vec<u8>, Tz),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Field {
    UserAgent,
    Browser,
    BrowserVersion,
    Os,
    OsVersion,
    Continent,
    Country,
    Subdivision1,
    Subdivision2,
    City,
    PostalCode,
    UsMetro,
    Organisation,
    ConnectionType,
    PageUrl,
    Referrer,
    Source,
}

impl Field {
    fn of(self, facts: &Facts) -> &str {
        match self {
            Self::UserAgent => &facts.user_agent,
            Self::Browser => &facts.browser,
            Self::BrowserVersion => &facts.browser_version,
            Self::Os => &facts.os,
            Self::OsVersion => &facts.os_version,
            Self::Continent => &facts.geo.continent,
            Self::Country => &facts.geo.country,
            Self::Subdivision1 => &facts.geo.subdivision_1,
            Self::Subdivision2 => &facts.geo.subdivision_2,
            Self::City => &facts.geo.city,
            Self::PostalCode => &facts.geo.postal_code,
            Self::UsMetro => &facts.geo.us_metro,
            Self::Organisation => &facts.geo.organisation,
            Self::ConnectionType => &facts.geo.connection_type,
            Self::PageUrl => &facts.page_url,
            Self::Referrer => &facts.referrer,
            Self::Source => &facts.source,
        }
    }
}

impl Check {
    fn new(
        condition: &Condition,
        rule_set: &impl Fn(i64) -> Option<Arc<Targeting>>,
    ) -> Result<Self, RuleError> {
        let text = |field, op: &TextOp, value: &str| Ok(Self::Text(field, Text::new(*op, value)?));
        let member = |field, op: &SetOp, values: &[String]| {
            Ok(Self::Member(field, Members::new(*op, values)))
        };
        match condition {
            Condition::Browser { name, op, version } => {
                Self::version(Field::Browser, name, Field::BrowserVersion, *op, version)
            }
            Condition::Os { name, op, version } => {
                let number;
                let version = if is_windows(name) {
                    number = windows_number(version);
                    &number
                } else {
                    version
                };
                Self::version(Field::Os, name, Field::OsVersion, *op, version)
            }
            Condition::ClientDomain { op, value } => Ok(Self::Suffix(Text::new(*op, value)?)),
            Condition::Ip { op, value } => {
                Ok(Self::Ip { network: value.trim().parse()?, inside: *op == AreaOp::Within })
            }
            Condition::Language { op, values } => Ok(Self::Language(Members::new(*op, values))),
            Condition::UserAgent { op, value } => text(Field::UserAgent, op, value),

            Condition::Continent { op, values } => member(Field::Continent, op, values),
            Condition::Country { op, values } => member(Field::Country, op, values),
            Condition::UsMetro { op, values } => member(Field::UsMetro, op, values),
            Condition::ConnectionType { op, values } => member(Field::ConnectionType, op, values),
            Condition::Subdivision1 { op, country, values } => Ok(Self::InCountry(
                normalise(country),
                Field::Subdivision1,
                Members::new(*op, values),
            )),
            Condition::Subdivision2 { op, country, values } => Ok(Self::InCountry(
                normalise(country),
                Field::Subdivision2,
                Members::new(*op, values),
            )),
            Condition::City { op, country, values } => {
                Ok(Self::InCountry(normalise(country), Field::City, Members::new(*op, values)))
            }
            Condition::PostalCode { op, value } => text(Field::PostalCode, op, value),
            Condition::Organisation { op, value } => text(Field::Organisation, op, value),
            Condition::LatLong { op, south, north, west, east } => {
                if ![south, north, west, east].iter().all(|n| n.is_finite()) {
                    return Err(RuleError::Area);
                }
                Ok(Self::Area {
                    inside: *op == AreaOp::Within,
                    south: *south,
                    north: *north,
                    west: *west,
                    east: *east,
                })
            }

            Condition::RuleSet { op, ids } => {
                let set = |id: &i64| rule_set(*id).ok_or(RuleError::RuleSet(*id));
                Ok(Self::RuleSets(*op, ids.iter().map(set).collect::<Result<_, _>>()?))
            }
            Condition::Hostname { op, values } => {
                Ok(Self::Hostname(Members::new(*op, &hostnames(values)?)))
            }
            Condition::RegistrableDomain { op, values } => {
                let domains: Vec<String> = hostnames(values)?
                    .into_iter()
                    .map(|host| registrable_domain(&host).map(str::to_owned).unwrap_or(host))
                    .collect();
                Ok(Self::RegistrableDomain(Members::new(*op, &domains)))
            }
            Condition::PageUrl { op, value } => text(Field::PageUrl, op, value),
            Condition::Referrer { op, value } => text(Field::Referrer, op, value),
            Condition::Source { op, value } => text(Field::Source, op, value),
            Condition::Variable { name, op, value } => {
                let name = name.trim().to_owned();
                if name.is_empty() {
                    return Err(RuleError::MissingName);
                }
                match op {
                    VariableOp::Text(op) => {
                        Ok(Self::VariableText(name, Text::new(*op, value.trim())?))
                    }
                    VariableOp::Number(op) => {
                        let value = value.trim().parse().map_err(|_| RuleError::Number)?;
                        Ok(Self::VariableNumber(name, *op, value))
                    }
                }
            }

            Condition::Date { op, date, timezone } => Ok(Self::Date(*op, *date, *timezone)),
            Condition::Day { op, values, timezone } => {
                Ok(Self::Day(*op, in_range(values, 6)?, *timezone))
            }
            Condition::Hour { op, values, timezone } => {
                Ok(Self::Hour(*op, in_range(values, 23)?, *timezone))
            }
        }
    }

    fn version(
        name: Field,
        expected: &str,
        version: Field,
        op: Option<Comparison>,
        value: &str,
    ) -> Result<Self, RuleError> {
        let test = match op {
            None => None,
            Some(op) => Some((op, parse_version(value.trim()).ok_or(RuleError::Version)?)),
        };
        Ok(Self::Version { name, expected: normalise(expected), version, test })
    }

    fn matches(&self, facts: &Facts) -> bool {
        match self {
            Self::Text(field, text) => text.matches(field.of(facts)),
            Self::Member(field, members) => members.matches(field.of(facts)),
            Self::InCountry(country, field, members) => {
                // Unknown places never match, not even "none of".
                let value = field.of(facts);
                !value.is_empty()
                    && !facts.geo.country.is_empty()
                    && (country.is_empty() || *country == normalise(&facts.geo.country))
                    && members.matches(value)
            }
            Self::Version { name, expected, version, test } => {
                if !expected.is_empty() && *expected != normalise(name.of(facts)) {
                    return false;
                }
                let Some((op, wanted)) = test else {
                    return true;
                };
                let mut actual = Cow::Borrowed(version.of(facts));
                if *version == Field::OsVersion && is_windows(&facts.os) {
                    actual = Cow::Owned(windows_number(&actual));
                }
                match leading_version(&actual) {
                    Some(actual) => op.holds(compare_versions(&actual, wanted)),
                    None => *op == Comparison::NotEqual,
                }
            }
            Self::Suffix(text) => text.matches_suffix(&facts.host),
            Self::Ip { network, inside } => {
                facts.ip.is_some_and(|ip| network.contains(ip)) == *inside
            }
            Self::Language(members) => {
                if facts.language.is_empty() || members.values.is_empty() {
                    return true;
                }
                let header = facts.language.to_lowercase();
                let accepted = header
                    .split(',')
                    .any(|lang| members.values.iter().any(|v| lang.trim().starts_with(v.as_str())));
                accepted == (members.op == SetOp::AnyOf)
            }
            Self::Area { inside, south, north, west, east } => {
                facts.geo.position.is_some_and(|(latitude, longitude)| {
                    (*south..=*north).contains(&latitude) && (*west..=*east).contains(&longitude)
                }) == *inside
            }
            Self::RuleSets(op, sets) => {
                if sets.is_empty() {
                    return true;
                }
                match op {
                    RuleSetOp::AllOf => sets.iter().all(|set| set.matches(facts)),
                    RuleSetOp::AnyOf => sets.iter().any(|set| set.matches(facts)),
                    RuleSetOp::NoneOf => !sets.iter().any(|set| set.matches(facts)),
                }
            }
            Self::Hostname(members) => members.matches_page(hostname(&facts.page_url).as_deref()),
            Self::RegistrableDomain(members) => {
                let host = hostname(&facts.page_url);
                members.matches_page(
                    host.as_deref().map(|host| registrable_domain(host).unwrap_or(host)),
                )
            }
            Self::VariableText(name, text) => match facts.params.get(name) {
                Some(value) => text.matches(value),
                None => text.negate,
            },
            Self::VariableNumber(name, op, wanted) => {
                match facts.params.get(name).and_then(|value| value.trim().parse::<f64>().ok()) {
                    Some(value) => value.partial_cmp(wanted).is_some_and(|o| op.holds(o)),
                    None => *op == Comparison::NotEqual,
                }
            }
            Self::Date(..) | Self::Day(..) | Self::Hour(..) => {
                self.time_matches(facts.now).unwrap_or(true)
            }
        }
    }

    /// None if the condition is not about time.
    fn time_matches(&self, time: DateTime<Utc>) -> Option<bool> {
        let member = |op: &SetOp, values: &[u8], value: u32| {
            values.is_empty()
                || values.iter().any(|v| u32::from(*v) == value) == (*op == SetOp::AnyOf)
        };
        match self {
            Self::Date(op, date, tz) => {
                Some(op.holds(time.with_timezone(tz).date_naive().cmp(date)))
            }
            Self::Day(op, days, tz) => {
                let day = time.with_timezone(tz).weekday().num_days_from_sunday();
                Some(member(op, days, day))
            }
            Self::Hour(op, hours, tz) => Some(member(op, hours, time.with_timezone(tz).hour())),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
struct Text {
    test: TextTest,
    negate: bool,
}

#[derive(Debug, Clone)]
enum TextTest {
    Anything,
    Equals(String),
    Contains(String),
    Regex(Regex),
}

impl Text {
    fn new(op: TextOp, value: &str) -> Result<Self, RuleError> {
        let test = match op {
            _ if value.is_empty() => TextTest::Anything,
            TextOp::Is | TextOp::IsNot => TextTest::Equals(value.to_lowercase()),
            TextOp::Contains | TextOp::NotContains => TextTest::Contains(value.to_lowercase()),
            TextOp::Matches | TextOp::NotMatches => TextTest::Regex(
                RegexBuilder::new(value)
                    .case_insensitive(true)
                    .build()
                    .map_err(|_| RuleError::Regex)?,
            ),
        };
        let negate = matches!(op, TextOp::IsNot | TextOp::NotContains | TextOp::NotMatches);
        Ok(Self { test, negate })
    }

    fn matches(&self, value: &str) -> bool {
        let hit = match &self.test {
            TextTest::Anything => return true,
            TextTest::Equals(wanted) => value.to_lowercase() == *wanted,
            TextTest::Contains(wanted) => value.to_lowercase().contains(wanted),
            TextTest::Regex(regex) => regex.is_match(value),
        };
        hit != self.negate
    }

    /// Client domains compare with the end of the host name, except for regular expressions.
    fn matches_suffix(&self, value: &str) -> bool {
        match &self.test {
            TextTest::Equals(wanted) | TextTest::Contains(wanted) => {
                value.to_lowercase().ends_with(wanted) != self.negate
            }
            TextTest::Anything | TextTest::Regex(_) => self.matches(value),
        }
    }
}

#[derive(Debug, Clone)]
struct Members {
    op: SetOp,
    values: HashSet<String>,
}

impl Members {
    fn new(op: SetOp, values: &[String]) -> Self {
        let values = values.iter().map(|v| normalise(v)).filter(|v| !v.is_empty()).collect();
        Self { op, values }
    }

    fn matches(&self, value: &str) -> bool {
        let found = !value.is_empty() && self.values.contains(&normalise(value));
        found == (self.op == SetOp::AnyOf)
    }

    /// An unknown page matches neither a whitelist nor a blacklist.
    fn matches_page(&self, value: Option<&str>) -> bool {
        self.values.is_empty() || value.is_some_and(|value| self.matches(value))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum IpMatch {
    Any,
    Masked { network: u32, mask: u32 },
    Network(IpNet),
}

impl IpMatch {
    fn contains(self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        match (self, ip) {
            (Self::Any, _) => true,
            (Self::Masked { network, mask }, IpAddr::V4(ip)) => {
                u32::from(ip) & mask == network & mask
            }
            (Self::Masked { .. }, IpAddr::V6(_)) => false,
            (Self::Network(network), ip) => network.contains(&ip),
        }
    }
}

impl std::str::FromStr for IpMatch {
    type Err = RuleError;

    fn from_str(value: &str) -> Result<Self, RuleError> {
        if value.is_empty() || value == "*" {
            return Ok(Self::Any);
        }
        if let Ok(network) = value.parse::<IpNet>() {
            return Ok(Self::Network(network));
        }
        if let Ok(ip) = value.parse::<IpAddr>() {
            return Ok(Self::Network(ip.into()));
        }
        if let Some((network, mask)) = value.split_once('/') {
            let parse = |s: &str| s.parse::<Ipv4Addr>().map(u32::from).map_err(|_| RuleError::Ip);
            return Ok(Self::Masked { network: parse(network)?, mask: parse(mask)? });
        }
        let parts: Vec<&str> = value.split('.').collect();
        if parts.len() != 4 {
            return Err(RuleError::Ip);
        }
        let (mut network, mut mask) = (0u32, 0u32);
        for part in parts {
            let (byte, bits) = match part {
                "*" => (0, 0),
                _ => (part.parse::<u8>().map_err(|_| RuleError::Ip)?, 255),
            };
            network = network << 8 | u32::from(byte);
            mask = mask << 8 | bits;
        }
        Ok(Self::Masked { network, mask })
    }
}

fn normalise(value: &str) -> String {
    value.trim().to_lowercase()
}

fn in_range(values: &[u8], max: u8) -> Result<Vec<u8>, RuleError> {
    match values.iter().find(|v| **v > max) {
        Some(value) => Err(RuleError::OutOfRange(*value)),
        None => Ok(values.to_vec()),
    }
}

fn is_windows(os: &str) -> bool {
    normalise(os) == "windows"
}

/// Windows versions before 7 are known by name. They compare by the numbers Revive gives them in
/// `OsVersion.res.inc.php`, and 7, 8, 8.1, 10 and 11 by their own. Each is one release, so 8 is
/// 8.0 and does not take in 8.1 as macOS 10 takes in 10.15.
fn windows_number(version: &str) -> String {
    let number = match normalise(version).as_str() {
        "95" => "3.5",
        "98" => "3.6",
        "me" => "3.7",
        "nt" | "nt 4.0" => "4",
        "2000" => "5",
        "xp" => "5.1",
        "vista" => "5.2",
        // Windows 8 and 8.1 on ARM.
        "rt" => "8",
        "rt 8.1" => "8.1",
        _ => version.trim(),
    };
    if number.contains('.') { number.to_owned() } else { format!("{number}.0") }
}

fn parse_version(version: &str) -> Option<Vec<u32>> {
    version.split('.').map(|part| part.parse().ok()).collect()
}

/// The numeric start of a version, such as 17.4 of `17.4b2`.
fn leading_version(version: &str) -> Option<Vec<u32>> {
    let end = version.find(|c: char| c != '.' && !c.is_ascii_digit()).unwrap_or(version.len());
    parse_version(version[..end].trim_end_matches('.'))
}

/// Compares as many parts as the rule gives, so 120.0.6099 equals 120.
fn compare_versions(actual: &[u32], wanted: &[u32]) -> Ordering {
    let part = |i| actual.get(i).copied().unwrap_or(0);
    wanted
        .iter()
        .enumerate()
        .map(|(i, wanted)| part(i).cmp(wanted))
        .find(|o| o.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// Accepts hostnames and URLs, and returns hostnames in ASCII form.
fn hostnames(values: &[String]) -> Result<Vec<String>, RuleError> {
    values
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(|value| {
            let url =
                if value.contains("://") { value.to_owned() } else { format!("http://{value}") };
            hostname(&url).ok_or_else(|| RuleError::Hostname(value.to_owned()))
        })
        .collect()
}

fn hostname(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    (!host.is_empty()).then(|| host.to_lowercase())
}

fn registrable_domain(host: &str) -> Option<&str> {
    psl::domain_str(host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn targeting(rules: serde_json::Value) -> Targeting {
        let rules: Vec<Rule> = serde_json::from_value(rules).unwrap();
        Targeting::new(&rules, |_| None).unwrap()
    }

    /// Evaluates a single rule.
    fn check(mut rule: serde_json::Value, facts: &Facts) -> bool {
        rule["logical"] = json!("and");
        targeting(json!([rule])).matches(facts)
    }

    fn error(mut rule: serde_json::Value) -> RuleError {
        rule["logical"] = json!("and");
        let rule: Rule = serde_json::from_value(rule).unwrap();
        Targeting::new(&[rule], |_| None).unwrap_err()
    }

    fn page(url: &str) -> Facts {
        Facts { page_url: url.into(), ..Default::default() }
    }

    fn source(op: &str, value: &str, logical: &str) -> serde_json::Value {
        json!({"type": "source", "op": op, "value": value, "logical": logical})
    }

    #[test]
    fn no_rules_match_everything() {
        assert!(targeting(json!([])).matches(&Facts::default()));
    }

    #[test]
    fn and_binds_tighter_than_or() {
        // a or (b and c)
        let rules = targeting(json!([
            source("contains", "a", "and"),
            source("contains", "b", "or"),
            source("contains", "c", "and"),
        ]));
        let hit = |s: &str| rules.matches(&Facts { source: s.into(), ..Default::default() });
        assert!(hit("a"));
        assert!(hit("bc"));
        assert!(!hit("b"));
        assert!(!hit("c"));
    }

    #[test]
    fn text_operators_ignore_case() {
        let facts = Facts { source: "Sports/Football".into(), ..Default::default() };
        let hit = |op, value| check(source(op, value, "and"), &facts);
        assert!(hit("is", "sports/football"));
        assert!(!hit("is_not", "SPORTS/football"));
        assert!(hit("contains", "FOOT"));
        assert!(!hit("not_contains", "foot"));
        assert!(hit("matches", r"^sports/\D+$"));
        assert!(!hit("not_matches", "^SPORTS"));
        assert!(hit("is", ""), "an empty value is no restriction");
        let unknown = Facts::default();
        assert!(!check(source("is", "x", "and"), &unknown));
        assert!(check(source("is_not", "x", "and"), &unknown));
    }

    #[test]
    fn browser_versions_compare_by_part() {
        let facts = |version: &str| Facts {
            browser: "Safari".into(),
            browser_version: version.into(),
            ..Default::default()
        };
        let hit = |op: serde_json::Value, wanted: &str, actual: &str| {
            check(
                json!({"type": "browser", "name": "safari", "op": op, "version": wanted}),
                &facts(actual),
            )
        };
        assert!(hit(json!(null), "", "17.4"));
        assert!(hit(json!("equal"), "17", "17.4.1"));
        assert!(!hit(json!("not_equal"), "17", "17.4.1"));
        assert!(hit(json!("not_equal"), "16", "17.4"));
        assert!(hit(json!("greater"), "10.9", "10.15"));
        assert!(hit(json!("less_or_equal"), "17.4", "17.4.9"));
        assert!(!hit(json!("less"), "17", "17.4"));
        assert!(!hit(json!("equal"), "17", ""));
        assert!(!check(json!({"type": "browser", "name": "Chrome", "op": null}), &facts("17")));
        assert_eq!(
            error(json!({"type": "browser", "name": "Chrome", "op": "equal", "version": "new"})),
            RuleError::Version
        );
    }

    #[test]
    fn windows_versions_go_by_name() {
        let facts = |version: &str| Facts {
            os: "Windows".into(),
            os_version: version.into(),
            ..Default::default()
        };
        let hit = |op: &str, rule: &str, version: &str| {
            let rule = json!({"type": "os", "name": "Windows", "op": op, "version": rule});
            check(rule, &facts(version))
        };
        assert!(hit("equal", "7", "7"));
        assert!(hit("greater", "XP", "7"));
        assert!(hit("greater_or_equal", "7", "7"));
        assert!(!hit("greater_or_equal", "8", "7"));
        assert!(hit("less", "10", "7"));
        assert!(hit("greater", "10", "11"), "11 is only known from what the browser reports");
        assert!(hit("equal", "8", "RT"), "Windows RT is Windows 8 on ARM");
        assert!(hit("equal", "8.1", "RT 8.1"), "and Windows RT 8.1 is Windows 8.1");
        assert!(hit("greater", "8", "RT 8.1"));
        assert!(hit("equal", "NT", "NT 4.0"));

        // As in Revive's OsVersion.res.inc.php, the names before Windows 7 have numbers.
        let names =
            ["95", "98", "ME", "NT 4.0", "2000", "XP", "Vista", "7", "8", "8.1", "10", "11"];
        for (at, name) in names.iter().enumerate() {
            let rule = |op| json!({"type": "os", "name": "Windows", "op": op, "version": name});
            let matching = |op| {
                let found = names.iter().filter(|version| check(rule(op), &facts(version)));
                found.copied().collect::<Vec<_>>()
            };
            assert_eq!(matching("equal"), [*name]);
            assert_eq!(matching("less"), names[..at], "before {name}");
        }
    }

    #[test]
    fn every_fact_has_its_rule() {
        let facts = Facts {
            user_agent: "Example/1.0".into(),
            referrer: "https://search.example/".into(),
            geo: Geo {
                continent: "EU".into(),
                country: "GB".into(),
                subdivision_1: "ENG".into(),
                subdivision_2: "WBK".into(),
                city: "Boxford".into(),
                postal_code: "OX1".into(),
                us_metro: "819".into(),
                organisation: "Example Ltd".into(),
                connection_type: "Cable/DSL".into(),
                position: None,
            },
            ..Default::default()
        };
        let rules = [
            json!({"type": "user_agent", "op": "contains", "value": "example/1"}),
            json!({"type": "referrer", "op": "contains", "value": "search.example"}),
            json!({"type": "continent", "op": "any_of", "values": ["NA", "EU"]}),
            json!({"type": "country", "op": "any_of", "values": ["GB"]}),
            json!({"type": "subdivision1", "op": "any_of", "country": "GB", "values": ["ENG"]}),
            json!({"type": "subdivision2", "op": "any_of", "country": "GB", "values": ["WBK"]}),
            json!({"type": "city", "op": "any_of", "country": "", "values": ["boxford"]}),
            json!({"type": "postal_code", "op": "is", "value": "ox1"}),
            json!({"type": "us_metro", "op": "any_of", "values": ["819"]}),
            json!({"type": "organisation", "op": "contains", "value": "example"}),
            json!({"type": "connection_type", "op": "any_of", "values": ["Cable/DSL"]}),
        ];
        for (i, rule) in rules.iter().enumerate() {
            assert!(check(rule.clone(), &facts), "{rule}");
            assert!(!check(rule.clone(), &Facts::default()), "unknown: {rule}");
            assert!(rules[i + 1..].iter().all(|other| other["type"] != rule["type"]));
        }
        let elsewhere =
            json!({"type": "subdivision1", "op": "any_of", "country": "US", "values": ["ENG"]});
        assert!(!check(elsewhere, &facts), "the same code in another country");
    }

    #[test]
    fn ip_addresses_match_patterns_and_networks() {
        let hit = |value: &str, ip: &str| {
            let facts = Facts { ip: Some(ip.parse().unwrap()), ..Default::default() };
            let within = check(json!({"type": "ip", "op": "within", "value": value}), &facts);
            let outside = check(json!({"type": "ip", "op": "outside", "value": value}), &facts);
            assert_ne!(within, outside);
            within
        };
        assert!(hit("10.1.2.3", "10.1.2.3"));
        assert!(!hit("10.1.2.3", "10.1.2.4"));
        assert!(hit("10.1.*.*", "10.1.200.4"));
        assert!(!hit("10.1.*.*", "10.2.0.4"));
        assert!(hit("10.1.2.0/255.255.255.0", "10.1.2.99"));
        assert!(hit("10.0.0.0/8", "10.200.1.1"));
        assert!(hit("10.0.0.0/8", "::ffff:10.1.1.1"));
        assert!(hit("2001:db8::/32", "2001:db8::1"));
        assert!(!hit("10.0.0.0/8", "2001:db8::1"));
        assert!(!hit("10.1.*.*", "2001:db8::1"));
        assert!(hit("*", "2001:db8::1"));
        for bad in ["10.1.2", "10.1.2.300", "nonsense", "10.1.2.0/nope"] {
            assert_eq!(error(json!({"type": "ip", "op": "within", "value": bad})), RuleError::Ip);
        }
    }

    #[test]
    fn languages_match_by_prefix() {
        let facts = Facts { language: "en-GB, de;q=0.8".into(), ..Default::default() };
        let hit = |op: &str, values: &[&str], facts: &Facts| {
            check(json!({"type": "language", "op": op, "values": values}), facts)
        };
        assert!(hit("any_of", &["en"], &facts));
        assert!(hit("any_of", &["fr", "de"], &facts));
        assert!(!hit("any_of", &["fr"], &facts));
        assert!(!hit("none_of", &["en-gb"], &facts));
        assert!(hit("any_of", &["fr"], &Facts::default()), "unknown languages are let through");
    }

    #[test]
    fn country_lists_treat_unknown_as_not_listed() {
        let facts = |country: &str| Facts {
            geo: Geo { country: country.into(), ..Default::default() },
            ..Default::default()
        };
        let hit = |op: &str, country: &str| {
            check(json!({"type": "country", "op": op, "values": ["SE", "de"]}), &facts(country))
        };
        assert!(hit("any_of", "se"));
        assert!(hit("any_of", "DE"));
        assert!(!hit("any_of", "FR"));
        assert!(!hit("any_of", ""));
        assert!(hit("none_of", "FR"));
        assert!(hit("none_of", ""));
        assert!(!hit("none_of", "SE"));
    }

    #[test]
    fn cities_and_subdivisions_belong_to_a_country() {
        let facts = |country: &str, city: &str| Facts {
            geo: Geo { country: country.into(), city: city.into(), ..Default::default() },
            ..Default::default()
        };
        let hit = |op: &str, country: &str, facts: &Facts| {
            check(json!({"type": "city", "op": op, "country": country, "values": ["Paris"]}), facts)
        };
        assert!(hit("any_of", "FR", &facts("FR", "Paris")));
        assert!(!hit("any_of", "US", &facts("FR", "Paris")));
        assert!(hit("any_of", "", &facts("US", "Paris")));
        assert!(hit("none_of", "FR", &facts("FR", "Lyon")));
        assert!(!hit("none_of", "FR", &facts("SE", "Lund")));
        assert!(!hit("none_of", "FR", &facts("FR", "")));
    }

    #[test]
    fn areas_need_a_position() {
        let hit = |op: &str, position| {
            let facts = Facts { geo: Geo { position, ..Default::default() }, ..Default::default() };
            check(
                json!({"type": "lat_long", "op": op, "south": 55.0, "north": 69.0, "west": 11.0, "east": 24.0}),
                &facts,
            )
        };
        assert!(hit("within", Some((59.3, 18.1))));
        assert!(!hit("within", Some((48.8, 2.3))));
        assert!(!hit("within", None));
        assert!(hit("outside", Some((48.8, 2.3))));
        assert!(hit("outside", None));
    }

    #[test]
    fn hostname_lists_match_exactly() {
        let hit = |op: &str, url: &str| {
            check(json!({"type": "hostname", "op": op, "values": ["www.Example.com"]}), &page(url))
        };
        assert!(hit("any_of", "https://www.example.com/a"));
        assert!(!hit("any_of", "https://example.com/a"));
        assert!(hit("none_of", "https://example.com/a"));
        assert!(!hit("any_of", ""), "an unknown page is not on a whitelist");
        assert!(!hit("none_of", ""), "an unknown page is not cleared by a blacklist");
    }

    #[test]
    fn domain_lists_include_subdomains_but_not_lookalikes() {
        let hit = |op: &str, url: &str| {
            check(
                json!({"type": "registrable_domain", "op": op, "values": ["example.co.uk", "sub.exämple.com"]}),
                &page(url),
            )
        };
        assert!(hit("any_of", "https://a.b.example.co.uk/"));
        assert!(hit("any_of", "https://www.xn--exmple-cua.com/"));
        assert!(!hit("any_of", "https://notexample.co.uk/"));
        assert!(!hit("any_of", "https://other.co.uk/"));
        assert!(hit("none_of", "https://other.co.uk/"));
    }

    #[test]
    fn client_domains_compare_the_end_of_the_name() {
        let facts = Facts { host: "dsl-12.Example.net".into(), ..Default::default() };
        let hit = |op: &str, value: &str| {
            check(json!({"type": "client_domain", "op": op, "value": value}), &facts)
        };
        assert!(hit("is", "example.net"));
        assert!(!hit("is", "dsl-12"));
        assert!(!hit("is_not", ".net"));
        assert!(hit("matches", "^dsl-"));
    }

    #[test]
    fn variables_compare_as_text_or_number() {
        let facts = Facts {
            params: HashMap::from([("age".into(), "30".into()), ("team".into(), "AIK".into())]),
            ..Default::default()
        };
        let hit = |name: &str, op: &str, value: &str| {
            check(json!({"type": "variable", "name": name, "op": op, "value": value}), &facts)
        };
        assert!(hit("age", "greater", "9"));
        assert!(!hit("age", "less", "9"));
        assert!(hit("team", "is", "aik"));
        assert!(!hit("team", "greater", "9"));
        assert!(!hit("missing", "is", "x"));
        assert!(hit("missing", "is_not", "x"));
        assert_eq!(
            error(json!({"type": "variable", "name": "", "op": "is", "value": "x"})),
            RuleError::MissingName
        );
        assert_eq!(
            error(json!({"type": "variable", "name": "a", "op": "less", "value": "x"})),
            RuleError::Number
        );
    }

    #[test]
    fn time_rules_use_their_own_timezone() {
        let at = |s: &str| Facts { now: s.parse().unwrap(), ..Default::default() };
        let hour =
            |tz: &str| json!({"type": "hour", "op": "any_of", "values": [0], "timezone": tz});
        assert!(check(hour("Europe/Stockholm"), &at("2026-12-18T23:30:00Z")));
        assert!(!check(hour("UTC"), &at("2026-12-18T23:30:00Z")));

        let saturday =
            json!({"type": "day", "op": "any_of", "values": [6], "timezone": "Europe/Stockholm"});
        assert!(check(saturday.clone(), &at("2026-12-18T23:30:00Z")));
        assert!(!check(saturday, &at("2026-12-18T22:30:00Z")));

        let until = json!({"type": "date", "op": "less_or_equal", "date": "2026-12-19", "timezone": "Europe/Stockholm"});
        assert!(check(until.clone(), &at("2026-12-19T22:59:59Z")));
        assert!(!check(until, &at("2026-12-19T23:00:00Z")));
        assert_eq!(
            error(json!({"type": "hour", "op": "any_of", "values": [24], "timezone": "UTC"})),
            RuleError::OutOfRange(24)
        );
    }

    #[test]
    fn schedule_ignores_everything_but_time() {
        let rules = targeting(json!([
            {"logical": "and", "type": "hour", "op": "any_of", "values": [8, 9], "timezone": "UTC"},
            {"logical": "and", "type": "country", "op": "any_of", "values": ["SE"]},
        ]));
        assert!(rules.has_schedule());
        assert!(rules.open_at("2026-12-19T08:00:00Z".parse().unwrap()));
        assert!(!rules.open_at("2026-12-19T10:00:00Z".parse().unwrap()));

        let or = targeting(json!([
            {"logical": "and", "type": "hour", "op": "any_of", "values": [8], "timezone": "UTC"},
            {"logical": "or", "type": "country", "op": "any_of", "values": ["SE"]},
        ]));
        assert!(or.open_at("2026-12-19T10:00:00Z".parse().unwrap()));
        assert!(!targeting(json!([source("is", "a", "and")])).has_schedule());
    }

    #[test]
    fn rule_sets_combine() {
        let sets: HashMap<i64, Arc<Targeting>> = [(1, "a"), (2, "b")]
            .into_iter()
            .map(|(id, value)| (id, Arc::new(targeting(json!([source("contains", value, "and")])))))
            .collect();
        let hit = |op: &str, ids: &[i64], value: &str| {
            let rule = json!([{"logical": "and", "type": "rule_set", "op": op, "ids": ids}]);
            let rules: Vec<Rule> = serde_json::from_value(rule).unwrap();
            Targeting::new(&rules, |id| sets.get(&id).cloned())
                .unwrap()
                .matches(&Facts { source: value.into(), ..Default::default() })
        };
        assert!(hit("all_of", &[1, 2], "ab"));
        assert!(!hit("all_of", &[1, 2], "a"));
        assert!(hit("any_of", &[1, 2], "a"));
        assert!(hit("none_of", &[1, 2], "c"));
        assert!(!hit("none_of", &[1, 2], "b"));
    }

    #[test]
    fn rules_name_the_sets_they_refer_to() {
        let rules: Vec<Rule> = serde_json::from_value(json!([
            {"logical": "and", "type": "rule_set", "op": "any_of", "ids": [4, 2]},
            source("is", "a", "or"),
        ]))
        .unwrap();
        assert_eq!(rules[0].rule_sets(), [4, 2]);
        assert_eq!(rules[1].rule_sets(), [] as [i64; 0]);
    }

    /// Without the set, nobody knows who the ad is for.
    #[test]
    fn rules_need_the_sets_they_refer_to() {
        for op in ["all_of", "any_of", "none_of"] {
            let rule = json!({"type": "rule_set", "op": op, "ids": [9]});
            assert!(error(rule).to_string().contains('9'), "{op}");
        }
    }

    #[test]
    fn empty_lists_are_no_restriction() {
        let facts = Facts {
            now: "2026-12-19T10:00:00Z".parse().unwrap(),
            language: "en".into(),
            ..page("https://www.example.com/")
        };
        let rules = [
            json!({"type": "language", "op": "any_of", "values": [" "]}),
            json!({"type": "hour", "op": "any_of", "values": [], "timezone": "UTC"}),
            json!({"type": "day", "op": "any_of", "values": [], "timezone": "UTC"}),
            json!({"type": "hostname", "op": "any_of", "values": []}),
            json!({"type": "rule_set", "op": "none_of", "ids": []}),
        ];
        for rule in rules {
            assert!(check(rule.clone(), &facts), "{rule}");
            assert!(check(rule.clone(), &Facts::default()), "unknown: {rule}");
        }
        let no_sets =
            targeting(json!([{"logical": "and", "type": "rule_set", "op": "none_of", "ids": []}]));
        assert!(no_sets.open_at("2026-12-19T10:00:00Z".parse().unwrap()));
        assert!(!no_sets.has_schedule());

        let any = |op: &str| {
            let facts = Facts { ip: Some("192.0.2.1".parse().unwrap()), ..Default::default() };
            check(json!({"type": "ip", "op": op, "value": " "}), &facts)
        };
        assert_eq!((any("within"), any("outside")), (true, false));
    }

    #[test]
    fn page_addresses_compare_as_text() {
        let rule = json!({"type": "page_url", "op": "contains", "value": "/sports/"});
        assert!(check(rule.clone(), &page("https://news.example/sports/1")));
        assert!(!check(rule, &page("https://news.example/arts/1")));
    }

    #[test]
    fn areas_need_finite_bounds() {
        let rule = Rule {
            logical: Logical::And,
            condition: Condition::LatLong {
                op: AreaOp::Within,
                south: f64::NAN,
                north: 69.0,
                west: 11.0,
                east: f64::INFINITY,
            },
        };
        assert_eq!(Targeting::new(&[rule], |_| None).unwrap_err(), RuleError::Area);
    }

    #[test]
    fn places_without_a_known_country_never_match() {
        let facts =
            Facts { geo: Geo { city: "Paris".into(), ..Default::default() }, ..Default::default() };
        for op in ["any_of", "none_of"] {
            let rule = json!({"type": "city", "op": op, "country": "", "values": ["Lyon"]});
            assert!(!check(rule, &facts), "{op}");
        }
    }

    #[test]
    fn versions_of_any_browser_can_be_compared() {
        let facts = |version: &str| Facts {
            browser: "Firefox".into(),
            browser_version: version.into(),
            ..Default::default()
        };
        let rule =
            json!({"type": "browser", "name": "", "op": "greater_or_equal", "version": "100"});
        assert!(check(rule.clone(), &facts("120.0")));
        assert!(!check(rule, &facts("99.9")));
    }

    #[test]
    fn only_windows_versions_go_by_name() {
        let facts = |os: &str, version: &str| Facts {
            os: os.into(),
            os_version: version.into(),
            ..Default::default()
        };
        let rule = |os: &str, version: &str| json!({"type": "os", "name": os, "op": "equal", "version": version});
        assert!(check(rule("macOS", "10"), &facts("macOS", "10.15")));
        assert!(!check(rule("macOS", "10"), &facts("macOS", "11.2")));
        assert!(check(rule("Windows", "10"), &facts("Windows", "10")));
        assert!(!check(rule("Windows", "10"), &facts("Windows", "11")));
    }

    #[test]
    fn hostname_lists_accept_addresses() {
        let rule =
            json!({"type": "hostname", "op": "any_of", "values": ["https://WWW.example.com/a"]});
        assert!(check(rule.clone(), &page("http://www.example.com/b")));
        assert!(!check(rule, &page("http://example.com/b")));
    }

    #[test]
    fn bad_patterns_are_rejected() {
        assert_eq!(
            error(json!({"type": "page_url", "op": "matches", "value": "("})),
            RuleError::Regex
        );
    }

    fn with_set(op: &str, set: serde_json::Value) -> Targeting {
        let set = Arc::new(targeting(set));
        let rule = json!([{"logical": "and", "type": "rule_set", "op": op, "ids": [1]}]);
        let rules: Vec<Rule> = serde_json::from_value(rule).unwrap();
        Targeting::new(&rules, |_| Some(set.clone())).unwrap()
    }

    #[test]
    fn schedules_in_rule_sets_count_for_planning() {
        let hour = json!({
            "logical": "and", "type": "hour", "op": "any_of", "values": [8], "timezone": "UTC"
        });
        let country = |logical: &str| json!({"logical": logical, "type": "country", "op": "any_of", "values": ["SE"]});
        let open = |op: &str, set: serde_json::Value| {
            let rules = with_set(op, set);
            assert!(rules.has_schedule(), "{op}");
            let at = |time: &str| rules.open_at(format!("2026-12-19T{time}:00Z").parse().unwrap());
            (at("08:30"), at("09:30"))
        };
        assert_eq!(open("any_of", json!([hour])), (true, false));
        assert_eq!(open("all_of", json!([hour, country("and")])), (true, false));
        assert_eq!(open("none_of", json!([hour])), (false, true));
        // Viewers from elsewhere can still see it.
        assert_eq!(open("none_of", json!([hour, country("and")])), (true, true));
        assert_eq!(open("none_of", json!([hour, country("or")])), (false, true));
        assert_eq!(open("any_of", json!([hour, country("or")])), (true, true));
        assert!(!with_set("any_of", json!([country("and")])).has_schedule());
    }
}
