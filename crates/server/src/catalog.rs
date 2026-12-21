//! Loads everything delivery needs into memory, so that serving an ad takes no database access.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use reoxide_core::capping::CapRule;
use reoxide_core::deliver::{Catalog, DeliverConfig};
use reoxide_core::html::track_clicks;
use reoxide_core::model::{
    AccountState, Ad, Candidate, Creative, FallbackImage, ImageSource, Zone, ZoneKind,
};
use reoxide_core::request::normalise_keywords;
use reoxide_core::select::{Odds, Pool, SelectConfig};
use reoxide_core::targeting::Targeting;
use reoxide_core::vast::Video;
use reoxide_entity::enums::{
    self, AccountKind, BannerKind, BannerStatus, CampaignStatus, ConversionStatus, ManagerStatus,
    VariableMethod, VariableType,
};
use reoxide_entity::{
    account, account_preference, advertiser, banner, banner_zone, campaign, campaign_tracker,
    manager, rule_set, tracker, tracker_append_code, tracker_variable, website, zone,
};
use sea_orm::{
    AccessMode, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, IsolationLevel, QueryFilter,
    QueryOrder, TransactionTrait,
};

use crate::maxmind::MaxMind;
use crate::settings::Settings;

/// Value of `ad_server` for banners whose links must stay as they are.
pub const NO_REWRITE: &str = "none";

#[derive(Debug, Default)]
pub struct Snapshot {
    pub settings: Settings,
    pub config: DeliverConfig,
    pub catalog: Catalog,
    pub trackers: HashMap<i64, Tracker>,
    /// Id, name and kind of the zones of each website, for tags that load a whole page at once.
    pub websites: HashMap<i64, Vec<(i64, String, ZoneKind)>>,
    /// Path of the downloaded GeoIP database in the bucket.
    pub geo_file: String,
}

#[derive(Debug, Clone)]
pub struct Tracker {
    pub method: VariableMethod,
    pub variables: Vec<Variable>,
    pub append_codes: Vec<String>,
    /// Status of new conversions by linked campaign.
    pub campaigns: HashMap<i64, ConversionStatus>,
}

#[derive(Debug, Clone)]
pub struct Variable {
    pub id: i64,
    pub name: String,
    pub data_type: VariableType,
    pub code: String,
}

pub async fn load(db: &DatabaseConnection) -> Result<Snapshot, DbErr> {
    // One consistent view, so that no ad refers to a campaign that another query missed.
    let db = db
        .begin_with_config(Some(IsolationLevel::RepeatableRead), Some(AccessMode::ReadOnly))
        .await?;
    let settings = Settings::load(&db).await?;
    let managers = by_id(manager::Entity::find().all(&db).await?, |m| m.id);
    let advertisers = by_id(advertiser::Entity::find().all(&db).await?, |a| a.id);
    let campaigns = by_id(campaign::Entity::find().all(&db).await?, |c| c.id);
    let banners = banner::Entity::find().order_by_asc(banner::Column::Id).all(&db).await?;
    let websites = by_id(website::Entity::find().all(&db).await?, |w| w.id);
    let zones = zone::Entity::find().order_by_asc(zone::Column::Id).all(&db).await?;
    let links =
        banner_zone::Entity::find().order_by_asc(banner_zone::Column::BannerId).all(&db).await?;
    let rule_sets = rule_set::Entity::find().all(&db).await?;
    let campaign_trackers = campaign_tracker::Entity::find().all(&db).await?;
    let trackers = tracker::Entity::find().all(&db).await?;
    let variables = tracker_variable::Entity::find()
        .order_by_asc(tracker_variable::Column::Id)
        .all(&db)
        .await?;
    let append_codes = tracker_append_code::Entity::find()
        .filter(tracker_append_code::Column::Paused.eq(false))
        .order_by_asc(tracker_append_code::Column::Position)
        .all(&db)
        .await?;
    let fallbacks = Fallbacks::load(&db, &settings).await?;
    let geo_file = MaxMind::load(&db).await?.file;
    db.commit().await?;

    let rule_sets: HashMap<i64, Arc<Targeting>> = rule_sets
        .into_iter()
        .filter_map(|set| match Targeting::new(&set.rules.0, |_| None) {
            Ok(targeting) => Some((set.id, Arc::new(targeting))),
            Err(error) => {
                tracing::error!(rule_set = set.id, %error, "rule set cannot be used");
                None
            }
        })
        .collect();
    let tracked: HashSet<i64> = campaign_trackers.iter().map(|link| link.campaign_id).collect();

    let mut snapshot = Snapshot {
        config: DeliverConfig {
            select: SelectConfig {
                ecpm_selection_rate: settings.delivery.ecpm_selection_rate,
                control_on_pure_cpm: settings.delivery.control_on_pure_cpm,
            },
            check_direct: settings.delivery.check_direct,
        },
        geo_file,
        ..Snapshot::default()
    };
    // Foreign keys keep the parents of every row and all of it is one snapshot, so each banner
    // finds its campaign and advertiser, and each zone its website and manager.
    let mut weights = HashMap::new();
    for banner in banners {
        let campaign = &campaigns[&banner.campaign_id];
        let advertiser = &advertisers[&campaign.advertiser_id];
        // An ad whose rules are broken must not be shown to everybody.
        let targeting = match Targeting::new(&banner.rules.0, |id| rule_sets.get(&id).cloned()) {
            Ok(targeting) => Arc::new(targeting),
            Err(error) => {
                tracing::error!(banner = banner.id, %error, "ad is not delivered");
                continue;
            }
        };
        let video = banner.video.clone().map(serde_json::from_value::<Video>).transpose();
        let video = match video {
            Ok(video) => video.unwrap_or_default(),
            Err(error) => {
                tracing::error!(banner = banner.id, %error, "video is not delivered");
                continue;
            }
        };
        weights.insert(banner.id, banner.weight);
        let direct_priority = banner.direct_priority;
        let ad = Arc::new(ad(banner, video, campaign, advertiser, targeting, &tracked));
        if ad.active {
            let odds = odds(&ad, weights[&ad.id], campaign, direct_priority, 1.0);
            let candidate = Candidate::new(ad.clone(), odds);
            snapshot.catalog.direct.push((i32::from(campaign.priority), candidate));
        }
        snapshot.catalog.ads.insert(ad.id, ad);
    }

    let mut pools: HashMap<i64, Pool<Candidate>> = HashMap::new();
    for link in links {
        let Some(ad) = snapshot.catalog.ads.get(&link.banner_id).filter(|ad| ad.active) else {
            continue;
        };
        let campaign = &campaigns[&ad.campaign_id];
        let odds = odds(ad, weights[&ad.id], campaign, link.priority, link.priority_factor);
        let pool = pools.entry(link.zone_id).or_default();
        if !pool.insert(i32::from(campaign.priority), Candidate::new(ad.clone(), odds)) {
            tracing::error!(campaign = campaign.id, "campaign has an unknown priority");
        }
    }
    for zone in zones {
        let website = &websites[&zone.website_id];
        let manager = &managers[&website.manager_id];
        let kind = zone_kind(zone.kind);
        snapshot.websites.entry(website.id).or_default().push((zone.id, zone.name, kind));
        let zone = Zone {
            id: zone.id,
            website_id: website.id,
            kind,
            account: match manager.status {
                ManagerStatus::Active => AccountState::Active,
                ManagerStatus::Paused => AccountState::Paused,
                ManagerStatus::Inactive => AccountState::Inactive,
            },
            width: zone.width,
            height: zone.height,
            cap: cap(zone.total_cap, zone.session_cap, zone.block_seconds),
            show_capped_without_cookie: zone.show_capped_without_cookie,
            chain: zone.chain_zone_id,
            prepend: zone.prepend,
            append: zone.append,
            append_always: zone.append_always,
            fallback: fallbacks.of(&[website.account_id, manager.account_id]),
            pool: pools.remove(&zone.id).unwrap_or_default(),
        };
        snapshot.catalog.zones.insert(zone.id, Arc::new(zone));
    }
    snapshot.trackers = build_trackers(trackers, variables, append_codes, campaign_trackers);
    snapshot.settings = settings;
    Ok(snapshot)
}

fn by_id<T>(rows: Vec<T>, id: impl Fn(&T) -> i64) -> HashMap<i64, T> {
    rows.into_iter().map(|row| (id(&row), row)).collect()
}

fn ad(
    banner: banner::Model,
    video: Video,
    campaign: &campaign::Model,
    advertiser: &advertiser::Model,
    targeting: Arc<Targeting>,
    tracked: &HashSet<i64>,
) -> Ad {
    let format = std::path::Path::new(&banner.file)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let seconds = |window: i32| window.max(0).unsigned_abs();
    Ad {
        id: banner.id,
        campaign_id: campaign.id,
        advertiser_id: advertiser.id,
        active: banner.status == BannerStatus::Running
            && campaign.status == CampaignStatus::Running,
        ends_at: campaign.ends_at,
        creative: match banner.kind {
            BannerKind::Image => Creative::Image(ImageSource::File(banner.file)),
            BannerKind::ExternalImage => Creative::Image(ImageSource::Url(banner.image_url)),
            BannerKind::Html => {
                let rewrite = banner.ad_server != NO_REWRITE;
                Creative::Html(track_clicks(&banner.html, &banner.click_url, rewrite))
            }
            BannerKind::Html5 => Creative::Html5(banner.file),
            BannerKind::Text => Creative::Text,
            BannerKind::VideoInline | BannerKind::VideoOverlay => Creative::Video {
                video: Box::new(video),
                video_file: banner.video_file,
                file: banner.file,
                html: banner.html,
            },
        },
        format,
        keywords: normalise_keywords(&banner.keywords),
        width: banner.width,
        height: banner.height,
        click_url: banner.click_url,
        target: banner.target,
        alt: banner.alt,
        body: banner.body,
        prepend: banner.prepend,
        append: banner.append,
        iframe_friendly: banner.iframe_friendly,
        targeting,
        cap: cap(banner.total_cap, banner.session_cap, banner.block_seconds),
        campaign_cap: cap(campaign.total_cap, campaign.session_cap, campaign.block_seconds),
        show_capped_without_cookie: campaign.show_capped_without_cookie,
        companion: campaign.companion,
        one_campaign_per_page: advertiser.one_campaign_per_page,
        view_window: if tracked.contains(&campaign.id) { seconds(campaign.view_window) } else { 0 },
        click_window: seconds(campaign.click_window),
    }
}

fn odds(ad: &Ad, weight: i32, campaign: &campaign::Model, priority: f64, factor: f64) -> Odds {
    Odds {
        ad_id: ad.id,
        campaign_id: campaign.id,
        weight: weight.max(0).unsigned_abs(),
        campaign_weight: campaign.weight.max(0).unsigned_abs(),
        priority,
        priority_factor: factor,
        ecpm: campaign.ecpm,
        revenue_type: campaign.revenue_type.map(Into::into),
    }
}

fn cap(total: i32, session: i32, block: i32) -> CapRule {
    let limit = |value: i32| value.max(0).unsigned_abs();
    CapRule { total: limit(total), session: limit(session), block: limit(block) }
}

fn zone_kind(kind: enums::ZoneKind) -> ZoneKind {
    match kind {
        enums::ZoneKind::Banner => ZoneKind::Banner,
        enums::ZoneKind::Interstitial => ZoneKind::Interstitial,
        enums::ZoneKind::Popup => ZoneKind::Popup,
        enums::ZoneKind::Text => ZoneKind::Text,
        enums::ZoneKind::Email => ZoneKind::Email,
        enums::ZoneKind::VideoInline | enums::ZoneKind::VideoOverlay => ZoneKind::Video,
    }
}

fn build_trackers(
    trackers: Vec<tracker::Model>,
    variables: Vec<tracker_variable::Model>,
    append_codes: Vec<tracker_append_code::Model>,
    links: Vec<campaign_tracker::Model>,
) -> HashMap<i64, Tracker> {
    let mut variables_of: HashMap<i64, Vec<Variable>> = HashMap::new();
    for variable in variables {
        variables_of.entry(variable.tracker_id).or_default().push(Variable {
            id: variable.id,
            name: variable.name,
            data_type: variable.data_type,
            code: variable.code,
        });
    }
    let mut codes_of: HashMap<i64, Vec<String>> = HashMap::new();
    for code in append_codes {
        codes_of.entry(code.tracker_id).or_default().push(code.code);
    }
    let mut campaigns_of: HashMap<i64, HashMap<i64, ConversionStatus>> = HashMap::new();
    for link in links {
        campaigns_of.entry(link.tracker_id).or_default().insert(link.campaign_id, link.status);
    }
    trackers
        .into_iter()
        .map(|tracker| {
            let built = Tracker {
                method: tracker.variable_method,
                variables: variables_of.remove(&tracker.id).unwrap_or_default(),
                append_codes: codes_of.remove(&tracker.id).unwrap_or_default(),
                campaigns: campaigns_of.remove(&tracker.id).unwrap_or_default(),
            };
            (tracker.id, built)
        })
        .collect()
}

pub const FALLBACK_IMAGE: &str = "default_banner_image_url";
pub const FALLBACK_URL: &str = "default_banner_destination_url";

/// Images to show when there is no ad. The website's setting wins over its manager's, which wins
/// over the administrator's and the server's.
struct Fallbacks {
    images: HashMap<i64, String>,
    urls: HashMap<i64, String>,
    admin: Option<i64>,
    server_image: String,
}

impl Fallbacks {
    async fn load(db: &impl sea_orm::ConnectionTrait, settings: &Settings) -> Result<Self, DbErr> {
        let preferences = account_preference::Entity::find()
            .filter(account_preference::Column::Name.is_in([FALLBACK_IMAGE, FALLBACK_URL]))
            .all(db)
            .await?;
        let admin = account::Entity::find()
            .filter(account::Column::Kind.eq(AccountKind::Admin))
            .one(db)
            .await?;
        let values = |name: &str| {
            let matching = preferences.iter().filter(|preference| preference.name == name);
            matching
                .filter_map(|p| Some((p.account_id, p.value.as_str()?.to_owned())))
                .filter(|(_, value)| !value.is_empty())
                .collect()
        };
        Ok(Self {
            images: values(FALLBACK_IMAGE),
            urls: values(FALLBACK_URL),
            admin: admin.map(|account| account.id),
            server_image: settings.fallback.image_url.clone(),
        })
    }

    fn of(&self, accounts: &[i64]) -> Option<FallbackImage> {
        let first = |values: &HashMap<i64, String>| {
            accounts.iter().chain(&self.admin).find_map(|account| values.get(account).cloned())
        };
        let image_url = first(&self.images).unwrap_or_else(|| self.server_image.clone());
        (!image_url.is_empty())
            .then(|| FallbackImage { image_url, click_url: first(&self.urls).unwrap_or_default() })
    }
}
