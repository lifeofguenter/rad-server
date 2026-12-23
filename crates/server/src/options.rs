//! How the server is started: command line and environment.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, anyhow, ensure};
use axum::http::HeaderMap;
use axum::http::header::HOST;
use clap::{Args, ValueEnum, value_parser};
use ipnet::IpNet;
use lettre::message::Mailbox;

use crate::storage::StorageOptions;

/// Where the server listens unless told otherwise.
pub const DEFAULT_LISTEN: &str = "0.0.0.0:8080";

#[derive(Debug, Clone, Args)]
pub struct Options {
    #[command(flatten)]
    pub database: DatabaseOptions,

    #[arg(long, env = "REDIS_URL", hide_env_values = true)]
    pub redis_url: String,

    /// Takes the place of the password in REDIS_URL.
    #[arg(long, env = "REDIS_PASSWORD", hide_env_values = true)]
    pub redis_password: Option<String>,

    #[arg(long, env = "LISTEN", default_value = DEFAULT_LISTEN)]
    pub listen: SocketAddr,

    /// Signs delivery URLs. All servers need the same one. At least 32 characters.
    #[arg(long, env = "SECRET", hide_env_values = true, value_parser = secret)]
    pub secret: String,

    /// Public address of the ad server, as used in tags.
    #[arg(long, env = "DELIVERY_URL", value_parser = base_url)]
    pub delivery_url: String,

    /// Public address of the admin, if it has a host name of its own.
    #[arg(long, env = "ADMIN_URL", value_parser = base_url)]
    pub admin_url: Option<String>,

    /// Public address of uploaded files: a CDN in front of the bucket. Has another host than the
    /// admin.
    #[arg(long, env = "FILES_URL", value_parser = base_url)]
    pub files_url: String,

    #[command(flatten)]
    pub storage: StorageOptions,

    /// Networks of proxies whose `X-Forwarded-For` header is believed.
    #[arg(long, env = "TRUSTED_PROXIES", value_delimiter = ',')]
    pub trusted_proxies: Vec<IpNet>,

    /// MaxMind databases (.mmdb). Replaced files are picked up while running.
    #[arg(long, env = "GEOIP_DATABASES", value_delimiter = ',')]
    pub geoip_databases: Vec<PathBuf>,

    /// An account at MaxMind for the free database of places. The admin cannot change it then.
    #[arg(long, env = "MAXMIND_ACCOUNT_ID", requires = "maxmind_license_key", value_parser = filled)]
    pub maxmind_account_id: Option<String>,

    #[arg(long, env = "MAXMIND_LICENSE_KEY", hide_env_values = true, requires = "maxmind_account_id", value_parser = filled)]
    pub maxmind_license_key: Option<String>,

    /// Where the database of an account comes from.
    #[arg(long, env = "MAXMIND_URL", default_value = "https://download.maxmind.com", hide = true, value_parser = base_url)]
    pub maxmind_url: String,

    /// For example `smtps://user:password@mail.example.com`. Without it no email is sent.
    #[arg(long, env = "SMTP_URL", hide_env_values = true)]
    pub smtp_url: Option<String>,

    /// Takes the place of the password in SMTP_URL.
    #[arg(long, env = "SMTP_PASSWORD", hide_env_values = true, requires = "smtp_url")]
    pub smtp_password: Option<String>,

    /// Sender of all emails, such as `Ad Operations <ads@example.com>`. The admin cannot change it
    /// then.
    #[arg(long, env = "SMTP_FROM", value_parser = mailbox)]
    pub smtp_from: Option<Mailbox>,

    /// Seconds until counts move from Redis to Postgres.
    #[arg(long, env = "STORE_INTERVAL", default_value_t = 60, value_parser = value_parser!(u64).range(1..))]
    pub store_interval: u64,

    #[arg(
        long,
        env = "ROLES",
        value_delimiter = ',',
        default_value = "delivery,admin,maintenance"
    )]
    pub roles: Vec<Role>,
}

/// Where Postgres is. Every command that uses it takes these.
#[derive(Debug, Clone, Args)]
pub struct DatabaseOptions {
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    pub database_url: String,

    /// Takes the place of the password in DATABASE_URL.
    #[arg(long, env = "DATABASE_PASSWORD", hide_env_values = true)]
    pub database_password: Option<String>,
}

impl DatabaseOptions {
    /// The URL to connect with.
    pub fn address(&self) -> anyhow::Result<String> {
        with_password(&self.database_url, self.database_password.as_deref(), "DATABASE_PASSWORD")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Role {
    Delivery,
    Admin,
    /// Moves statistics to the database and works out priorities.
    Maintenance,
}

fn secret(value: &str) -> Result<String, String> {
    if value.len() < 32 {
        return Err("needs at least 32 characters".into());
    }
    Ok(value.to_owned())
}

fn filled(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("must not be empty".into());
    }
    Ok(value.to_owned())
}

fn mailbox(value: &str) -> Result<Mailbox, String> {
    value
        .trim()
        .parse()
        .map_err(|_| "needs to be an address, such as `Name <name@example.com>`".into())
}

fn base_url(value: &str) -> Result<String, String> {
    // The parser refuses HTTP and HTTPS without a host.
    let url = url::Url::parse(value).map_err(|error| error.to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("needs to start with http:// or https://".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("must not have a query or fragment".into());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

impl Options {
    /// Refuses addresses that would break ads or put the admin at risk.
    pub fn check(&self) -> anyhow::Result<()> {
        ensure!(
            host(&self.files_url) != host(self.admin_address()),
            "FILES_URL needs another host than the admin, as uploaded ads contain scripts"
        );
        ensure!(
            self.files_url.starts_with("https:") || !self.is_secure(),
            "FILES_URL has to use HTTPS like DELIVERY_URL, or browsers block the files"
        );
        Ok(())
    }

    /// With a host of its own, where no ads are served, ad code cannot reach the admin's session.
    pub fn shares_host(&self) -> bool {
        self.admin_url.as_ref().is_none_or(|admin| host(admin) == host(&self.delivery_url))
    }

    /// Whether the admin answers requests for this host. With a host of its own it does so there
    /// only.
    pub fn is_admin_host(&self, requested: &str) -> bool {
        let Some(admin) = &self.admin_url else { return true };
        let authority = admin.split_once("://").map_or("", |(_, rest)| rest);
        authority.split('/').next().is_some_and(|host| host.eq_ignore_ascii_case(requested))
    }

    /// Address of the admin, for links in emails.
    pub fn admin_address(&self) -> &str {
        self.admin_url.as_deref().unwrap_or(&self.delivery_url)
    }

    pub fn is_secure(&self) -> bool {
        self.delivery_url.starts_with("https:")
    }

    /// The URL to connect to Redis with.
    pub fn redis_address(&self) -> anyhow::Result<String> {
        with_password(&self.redis_url, self.redis_password.as_deref(), "REDIS_PASSWORD")
    }

    /// The URL to send emails with, if there is one.
    pub fn smtp_address(&self) -> anyhow::Result<Option<String>> {
        let password = self.smtp_password.as_deref();
        self.smtp_url
            .as_deref()
            .map(|url| with_password(url, password, "SMTP_PASSWORD"))
            .transpose()
    }

    /// The account at MaxMind that the server was started with: its ID and license key.
    pub fn maxmind_account(&self) -> Option<(&str, &str)> {
        self.maxmind_account_id.as_deref().zip(self.maxmind_license_key.as_deref())
    }
}

/// The host a request was sent to.
pub fn requested_host(headers: &HeaderMap) -> &str {
    headers.get(HOST).and_then(|host| host.to_str().ok()).unwrap_or_default()
}

/// A password that was given by itself takes the place of the one in the URL. It can then be kept as
/// a secret, which a URL built around it is not: CI, for one, hides a secret in its logs, but not
/// the secret encoded for a URL. Errors leave the URL out, as it may hold a password too.
fn with_password(url: &str, password: Option<&str>, name: &str) -> anyhow::Result<String> {
    let Some(password) = password else { return Ok(url.to_owned()) };
    let mut url = url::Url::parse(url).with_context(|| format!("{name} needs a URL to go into"))?;
    url.set_password(Some(password)).map_err(|()| anyhow!("{name} needs a URL with a host"))?;
    Ok(url.into())
}

fn host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        options: Options,
    }

    #[test]
    fn files_are_kept_away_from_the_admin() {
        let check = |delivery: &str, admin: Option<&str>, files: &str| {
            let secret = "x".repeat(32);
            let mut arguments = vec!["test", "--database-url", "x", "--redis-url", "x"];
            arguments.extend(["--s3-bucket", "x", "--secret", &secret]);
            arguments.extend(["--delivery-url", delivery, "--files-url", files]);
            arguments.extend(admin.iter().flat_map(|admin| ["--admin-url", admin]));
            let checked = Cli::parse_from(arguments).options.check();
            checked.map_err(|error| error.to_string())
        };
        let ads = "https://ads.example";
        assert_eq!(check(ads, None, "https://cdn.example/ads"), Ok(()));
        let is_refused = |result: Result<(), String>, name: &str| {
            assert!(result.unwrap_err().contains(name));
        };
        is_refused(check(ads, None, "https://ADS.example:444/files"), "another host");
        let admin = Some("https://admin.example");
        is_refused(check(ads, admin, "https://admin.example/files"), "another host");
        assert_eq!(check(ads, admin, "https://ads.example/files"), Ok(()));
        is_refused(check(ads, None, "http://cdn.example"), "HTTPS");
        assert_eq!(check("http://ads.example", None, "http://cdn.example"), Ok(()));
    }

    fn parse(more: &[&str]) -> Result<Options, String> {
        let secret = "x".repeat(32);
        let mut arguments = vec!["test", "--database-url", "x", "--redis-url", "x"];
        arguments.extend(["--s3-bucket", "x", "--secret", &secret]);
        arguments.extend([
            "--delivery-url",
            "https://ads.example",
            "--files-url",
            "https://cdn.example",
        ]);
        arguments.extend(more);
        Cli::try_parse_from(arguments).map(|cli| cli.options).map_err(|error| error.to_string())
    }

    #[test]
    fn an_account_at_maxmind_needs_both_values() {
        assert_eq!(parse(&[]).unwrap().maxmind_account(), None);
        let both =
            parse(&["--maxmind-account-id", " 42 ", "--maxmind-license-key", "key"]).unwrap();
        assert_eq!(both.maxmind_account(), Some(("42", "key")));
        assert!(parse(&["--maxmind-account-id", "42"]).unwrap_err().contains("license-key"));
        assert!(parse(&["--maxmind-license-key", "key"]).unwrap_err().contains("account-id"));
        let empty = parse(&["--maxmind-account-id", " ", "--maxmind-license-key", "key"]);
        assert!(empty.unwrap_err().contains("must not be empty"));
    }

    #[test]
    fn the_sender_is_an_address() {
        let sender = parse(&["--smtp-from", "Ad Operations <ads@example.com>"]).unwrap().smtp_from;
        let sender = sender.unwrap();
        assert_eq!(
            (sender.name.as_deref(), sender.email.to_string().as_str()),
            (Some("Ad Operations"), "ads@example.com")
        );
        assert_eq!(
            parse(&["--smtp-from", "ads@example.com"]).unwrap().smtp_from.unwrap().name,
            None
        );
        assert!(parse(&["--smtp-from", "Ad Operations"]).unwrap_err().contains("such as"));
    }

    #[test]
    fn passwords_may_come_by_themselves() {
        let options = parse(&[]).unwrap();
        assert_eq!(options.database.address().unwrap(), "x", "used as it is");
        assert_eq!(options.redis_address().unwrap(), "x");
        assert_eq!(options.smtp_address().unwrap(), None);
        let with_urls = |mut options: Options| {
            options.database.database_url = "postgres://ads:old@db.example:5432/ads".into();
            options.redis_url = "redis://cache.example:6380/32".into();
            options
        };
        let smtp = ["--smtp-url", "smtps://user@mail.example"];
        let options = with_urls(parse(&smtp).unwrap());
        assert_eq!(options.smtp_address().unwrap().unwrap(), "smtps://user@mail.example");
        let passwords = ["--database-password", "p@ss/word", "--redis-password", "secret"];
        let options = parse(&[&smtp[..], &passwords, &["--smtp-password", "#s"]].concat());
        let options = with_urls(options.unwrap());
        let database = options.database.address().unwrap();
        assert_eq!(database, "postgres://ads:p%40ss%2Fword@db.example:5432/ads", "in place of old");
        assert_eq!(options.redis_address().unwrap(), "redis://:secret@cache.example:6380/32");
        assert_eq!(options.smtp_address().unwrap().unwrap(), "smtps://user:%23s@mail.example");
    }

    #[test]
    fn a_password_needs_a_url_with_a_host() {
        let error = |url: &str| with_password(url, Some("secret"), "PASSWORD").unwrap_err();
        let error = |url: &str| format!("{:#}", error(url));
        assert_eq!(error("x"), "PASSWORD needs a URL to go into: relative URL without a base");
        assert_eq!(
            error("postgres:///ads?host=/run/postgresql"),
            "PASSWORD needs a URL with a host"
        );
        let alone = parse(&["--smtp-password", "secret"]).unwrap_err();
        assert!(alone.contains("--smtp-url"), "{alone}");
    }

    #[test]
    fn short_secrets_and_odd_addresses_are_refused() {
        assert_eq!(secret(&"x".repeat(31)), Err("needs at least 32 characters".to_owned()));
        assert_eq!(secret(&"x".repeat(32)), Ok("x".repeat(32)));
        let address = |value: &str| base_url(value);
        assert_eq!(address("https://ads.example/path/"), Ok("https://ads.example/path".into()));
        let scheme = "needs to start with http:// or https://";
        assert_eq!(address("ftp://ads.example"), Err(scheme.into()));
        let extra = "must not have a query or fragment";
        assert_eq!(address("https://ads.example/?page=1"), Err(extra.into()));
        assert_eq!(address("https://ads.example/#top"), Err(extra.into()));
        assert_eq!(address("ads.example"), Err("relative URL without a base".into()));
        for nowhere in ["http://", "https://:443/ads", "http:///"] {
            assert_eq!(address(nowhere), Err("empty host".into()), "{nowhere}");
        }
    }
}
