//! Where a viewer is, from MaxMind databases (GeoIP2 or GeoLite2).

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use maxminddb::{MaxMindDbError, Reader};
use reoxide_core::targeting::Geo;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Default)]
pub struct GeoDatabases {
    readers: Vec<Reader<Vec<u8>>>,
    files: Vec<(PathBuf, Option<SystemTime>)>,
    /// Path in the bucket of the one that was downloaded.
    downloaded: String,
    about: Vec<GeoDatabase>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct GeoDatabase {
    /// Nothing for the one that was downloaded.
    pub file: Option<String>,
    pub state: GeoState,
    /// MaxMind's name for what is in it.
    pub kind: Option<String>,
    pub built_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum GeoState {
    Open,
    Missing,
    /// There is a file, but it is no database.
    Unreadable,
}

/// What databases know about a viewer, and so what rules can look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum GeoDetail {
    Country,
    City,
    Organisation,
    ConnectionType,
}

/// The parts used of any of the databases: city, country, ISP and connection type.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Record<'a> {
    #[serde(borrow)]
    continent: Place<'a>,
    country: Place<'a>,
    subdivisions: Vec<Place<'a>>,
    city: Place<'a>,
    postal: Postal<'a>,
    location: Location,
    isp: Option<&'a str>,
    organization: Option<&'a str>,
    connection_type: Option<&'a str>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Place<'a> {
    code: Option<&'a str>,
    iso_code: Option<&'a str>,
    #[serde(borrow)]
    names: Names<'a>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Names<'a> {
    en: Option<&'a str>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Postal<'a> {
    code: Option<&'a str>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Location {
    latitude: Option<f64>,
    longitude: Option<f64>,
    metro_code: Option<u16>,
}

impl GeoDatabases {
    /// A database that cannot be read is reported and left out, so that ads are still served.
    pub fn open(paths: &[PathBuf], downloaded: Option<(String, Vec<u8>)>) -> Self {
        let mut databases = Self::default();
        if let Some((path, content)) = downloaded {
            databases.add(None, Reader::from_source(content));
            databases.downloaded = path;
        }
        for path in paths {
            databases.add(Some(path), Reader::open_readfile(path));
            databases.files.push((path.clone(), modified(path)));
        }
        databases
    }

    fn add(&mut self, path: Option<&Path>, opened: Result<Reader<Vec<u8>>, MaxMindDbError>) {
        let file = path.map(|path| path.display().to_string());
        self.about.push(match opened {
            Ok(reader) => {
                let metadata = reader.metadata();
                let built_at = i64::try_from(metadata.build_epoch).ok();
                let about = GeoDatabase {
                    file,
                    state: GeoState::Open,
                    kind: Some(metadata.database_type.clone()),
                    built_at: built_at.and_then(|time| DateTime::from_timestamp(time, 0)),
                };
                self.readers.push(reader);
                about
            }
            Err(error) => {
                tracing::error!(file, %error, "no GeoIP database");
                let is_missing = path.is_some_and(|path| !path.exists());
                let state = if is_missing { GeoState::Missing } else { GeoState::Unreadable };
                GeoDatabase { file, state, kind: None, built_at: None }
            }
        });
    }

    pub fn describe(&self) -> Vec<GeoDatabase> {
        self.about.clone()
    }

    pub fn downloaded(&self) -> &str {
        &self.downloaded
    }

    /// Goes by the names MaxMind gives its databases.
    pub fn details(&self) -> Vec<GeoDetail> {
        use GeoDetail::*;
        let kinds = self.about.iter().filter_map(|about| about.kind.as_deref());
        let mut details: Vec<_> = kinds
            .flat_map(|kind| {
                let has_city = kind.contains("City") || kind.contains("Enterprise");
                [
                    (Country, has_city || kind.contains("Country")),
                    (City, has_city),
                    (Organisation, kind.contains("ISP")),
                    (ConnectionType, kind.contains("Connection-Type")),
                ]
            })
            .filter_map(|(detail, is_known)| is_known.then_some(detail))
            .collect();
        details.sort_unstable();
        details.dedup();
        details
    }

    pub fn is_outdated(&self) -> bool {
        self.files.iter().any(|(path, opened)| modified(path) != *opened)
    }

    pub fn lookup(&self, ip: IpAddr) -> Geo {
        let mut geo = Geo::default();
        for reader in &self.readers {
            let record = reader.lookup(ip).and_then(|result| result.decode::<Record>());
            match record {
                Ok(Some(record)) => record.add_to(&mut geo),
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "GeoIP lookup failed"),
            }
        }
        geo
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|metadata| metadata.modified()).ok()
}

impl Record<'_> {
    fn add_to(self, geo: &mut Geo) {
        let set = |field: &mut String, value: Option<&str>| {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                value.clone_into(field);
            }
        };
        set(&mut geo.continent, self.continent.code);
        set(&mut geo.country, self.country.iso_code);
        set(&mut geo.subdivision_1, self.subdivisions.first().and_then(|place| place.iso_code));
        set(&mut geo.subdivision_2, self.subdivisions.get(1).and_then(|place| place.iso_code));
        set(&mut geo.city, self.city.names.en);
        set(&mut geo.postal_code, self.postal.code);
        set(&mut geo.organisation, self.organization.or(self.isp));
        set(&mut geo.connection_type, self.connection_type);
        if let Some(code) = self.location.metro_code {
            geo.us_metro = code.to_string();
        }
        if let (Some(latitude), Some(longitude)) = (self.location.latitude, self.location.longitude)
        {
            geo.position = Some((latitude, longitude));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MaxMind's own test databases, from https://github.com/maxmind/MaxMind-DB.
    fn database(name: &str) -> PathBuf {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/maxmind");
        data.join(format!("GeoIP2-{name}-Test.mmdb"))
    }

    fn look_up(databases: &GeoDatabases, ip: &str) -> Geo {
        databases.lookup(ip.parse().unwrap())
    }

    #[test]
    fn several_databases_complete_each_other() {
        let all = ["City", "ISP", "Connection-Type"].map(database);
        let databases = GeoDatabases::open(&all, None);

        let boxford = look_up(&databases, "2.125.160.217");
        assert_eq!((&*boxford.continent, &*boxford.country), ("EU", "GB"));
        assert_eq!((&*boxford.subdivision_1, &*boxford.subdivision_2), ("ENG", "WBK"));
        assert_eq!((&*boxford.city, &*boxford.postal_code), ("Boxford", "OX1"));
        assert_eq!((boxford.position, &*boxford.us_metro), (Some((51.75, -1.25)), ""));

        let milton = look_up(&databases, "216.160.83.57");
        assert_eq!((&*milton.city, &*milton.us_metro), ("Milton", "819"));
        assert_eq!(look_up(&databases, "2001:480:10::1").city, "San Diego");

        // The organisation says more than its provider, which stands in if there is none.
        assert_eq!(look_up(&databases, "12.87.118.1").organisation, "AT&T Worldnet Services");
        assert_eq!(look_up(&databases, "5.83.124.1").organisation, "WifiNetCom");
        assert_eq!(look_up(&databases, "1.0.1.1").connection_type, "Cellular");

        let nowhere = look_up(&databases, "127.0.0.1");
        assert_eq!((&*nowhere.country, nowhere.position), ("", None));
    }

    #[test]
    fn unreadable_databases_do_not_stop_the_others() {
        let broken = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let paths = ["missing.mmdb".into(), broken, database("City")];
        let databases = GeoDatabases::open(&paths, None);
        assert_eq!(look_up(&databases, "2.125.160.217").country, "GB");
        let states: Vec<_> = databases.describe().into_iter().map(|about| about.state).collect();
        assert_eq!(states, [GeoState::Missing, GeoState::Unreadable, GeoState::Open]);
    }

    #[test]
    fn the_databases_say_what_they_know() {
        use GeoDetail::*;
        let details = |names: &[&str]| {
            let paths: Vec<_> = names.iter().map(|name| database(name)).collect();
            GeoDatabases::open(&paths, None).details()
        };
        assert_eq!(details(&[]), []);
        assert_eq!(details(&["City"]), [Country, City]);
        assert_eq!(details(&["Connection-Type", "ISP"]), [Organisation, ConnectionType]);
        assert_eq!(details(&["nothing"]), []);
    }

    #[test]
    fn a_downloaded_database_works_like_a_file() {
        let content = std::fs::read(database("City")).unwrap();
        let databases = GeoDatabases::open(&[database("ISP")], Some(("geoip-1".into(), content)));
        assert_eq!(databases.downloaded(), "geoip-1");
        assert_eq!(databases.describe().len(), 2);
        assert_eq!(look_up(&databases, "2.125.160.217").country, "GB");
        assert_eq!(look_up(&databases, "12.87.118.1").organisation, "AT&T Worldnet Services");
    }

    #[test]
    fn a_record_that_cannot_be_read_leaves_the_others() {
        // MaxMind's test database, in which the connection type of 1.0.1.0/24 is a number
        // instead of text: 0x48 starts a text of 8 bytes, 0xC4 a number of 4.
        let mut content = std::fs::read(database("Connection-Type")).unwrap();
        let at = content.windows(9).position(|bytes| bytes == b"\x48Cellular").unwrap();
        content[at] = 0xC4;
        let databases = GeoDatabases::open(&[database("City")], Some(("geoip-2".into(), content)));
        let broken = look_up(&databases, "1.0.1.1");
        assert_eq!((&*broken.connection_type, &*broken.country), ("", ""));
        let boxford = look_up(&databases, "2.125.160.217");
        assert_eq!((&*boxford.connection_type, &*boxford.country), ("Cable/DSL", "GB"));
    }

    #[test]
    fn replaced_files_are_noticed() {
        let path = std::env::temp_dir().join(format!("reoxide-{}.mmdb", uuid::Uuid::new_v4()));
        std::fs::copy(database("ISP"), &path).unwrap();
        let databases = GeoDatabases::open(std::slice::from_ref(&path), None);
        assert!(!databases.is_outdated());
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        assert!(databases.is_outdated());
        std::fs::remove_file(&path).unwrap();
        assert!(databases.is_outdated(), "a removed file");
    }
}
