//! Settings an administrator can change at runtime. Stored as one JSON value per group; whatever
//! is missing has its default. Defaults are those of Revive's `dist.conf.php`.

use reoxide_core::interval::OperationInterval;
use reoxide_entity::enums::BannerKind;
use reoxide_entity::setting;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveValue::Set, ConnectionTrait, DbErr, EntityTrait};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::admin::tags::TagKind;

/// Name of this product.
pub const PRODUCT: &str = "reoxide Ad Server";

/// Revive plans ads for idle zones as if the default forecast was this share of their traffic.
const IDLE_SHARE: f64 = 0.05;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Settings {
    pub delivery: Delivery,
    pub banners: Banners,
    pub logging: Logging,
    pub priority: Priority,
    pub cookies: Cookies,
    pub fallback: Fallback,
    pub email: Email,
    pub security: Security,
    pub interface: Interface,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Delivery {
    /// Apply caps and delivery rules to ads requested without a zone.
    pub check_direct: bool,
    /// Offer tags that request ads without a zone.
    pub offer_direct: bool,
    pub ecpm_selection_rate: f64,
    pub control_on_pure_cpm: bool,
    /// Seconds a click or view URL may be used. 0 is forever.
    pub click_url_validity: u32,
    pub view_url_validity: u32,
    pub link_rel: String,
}

impl Default for Delivery {
    fn default() -> Self {
        Self {
            check_direct: true,
            offer_direct: false,
            ecpm_selection_rate: 0.9,
            control_on_pure_cpm: true,
            click_url_validity: 0,
            view_url_validity: 0,
            link_rel: "noopener nofollow".into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Banners {
    /// Nobody can add banners of these kinds. Those that exist stay as they are.
    pub disabled_kinds: Vec<BannerKind>,
    /// Nobody gets codes of these kinds. Those on websites keep working.
    pub disabled_tags: Vec<TagKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Logging {
    pub requests: bool,
    pub impressions: bool,
    pub clicks: bool,
    pub conversions: bool,
    /// Seconds after a view or a click in which new campaigns count conversions.
    pub view_window: i32,
    pub click_window: i32,
    /// Seconds in which further clicks of a viewer on the same ad are not counted.
    pub click_block_seconds: u32,
    /// Neither count nor redirect for ads that are no longer running.
    pub block_inactive: bool,
    pub reverse_lookup: bool,
    /// Set the last part of viewer addresses to 0 before anything uses them.
    pub anonymise_ip: bool,
    /// Give every viewer an id of their own instead of the same one.
    pub identify_viewers: bool,
    /// Addresses, with `*` for any part, and host names whose events are not counted.
    pub ignore_hosts: Vec<String>,
    /// Parts of user agents whose events are not counted.
    pub ignore_user_agents: Vec<String>,
    /// If set, only events from user agents containing one of these are counted.
    pub only_user_agents: Vec<String>,
}

impl Default for Logging {
    fn default() -> Self {
        Self {
            requests: false,
            impressions: true,
            clicks: true,
            conversions: true,
            view_window: 0,
            click_window: 0,
            click_block_seconds: 0,
            block_inactive: true,
            reverse_lookup: false,
            anonymise_ip: true,
            identify_viewers: false,
            ignore_hosts: Vec::new(),
            ignore_user_agents: Vec::new(),
            only_user_agents: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Priority {
    /// Minutes. Must divide an hour.
    pub interval_minutes: u32,
    /// Percent to deliver on top of what a campaign needs to reach its target.
    pub overdelivery_percent: f64,
    pub default_click_ratio: f64,
    pub default_conversion_ratio: f64,
    /// An ad's own ratios are used once it has this many impressions within this many days.
    pub ratio_impressions: i64,
    pub ratio_days: i64,
}

impl Default for Priority {
    fn default() -> Self {
        Self {
            interval_minutes: 60,
            overdelivery_percent: 0.0,
            default_click_ratio: 0.005,
            default_conversion_ratio: 0.0001,
            ratio_impressions: 10_000,
            ratio_days: 30,
        }
    }
}

impl Priority {
    /// Saving rejects invalid intervals, so the default only guards against edits by hand.
    pub fn interval(&self) -> OperationInterval {
        OperationInterval::new(self.interval_minutes).unwrap_or_default()
    }

    /// Impressions assumed for a zone nobody has seen yet.
    pub fn default_forecast(&self) -> i64 {
        (10 * i64::from(self.interval().minutes()) / 60).max(1)
    }

    /// Forecast for zones that had no impressions in the last interval.
    pub fn idle_forecast(&self) -> f64 {
        self.default_forecast() as f64 / IDLE_SHARE
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Cookies {
    pub enabled: bool,
    /// Empty for the delivery host only.
    pub domain: String,
    pub lifetime_seconds: i64,
    /// Bytes per cookie. The oldest entries are dropped to stay below.
    pub max_size: usize,
}

impl Default for Cookies {
    fn default() -> Self {
        Self { enabled: true, domain: String::new(), lifetime_seconds: 31_536_000, max_size: 2048 }
    }
}

/// What to show if there is no ad and neither the website nor its manager say otherwise.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Fallback {
    pub image_url: String,
    pub unknown_zone_html: String,
    pub paused_account_html: String,
    pub inactive_account_html: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Email {
    pub from_name: String,
    pub from_address: String,
    pub from_company: String,
    pub use_manager_details: bool,
    pub log_outgoing: bool,
    pub enabled: bool,
}

impl Default for Email {
    fn default() -> Self {
        Self {
            from_name: String::new(),
            from_address: String::new(),
            from_company: String::new(),
            use_manager_details: true,
            log_outgoing: true,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Security {
    pub password_min_length: usize,
    /// Let managers add users of other accounts to their own, and search all users.
    pub link_existing_users: bool,
}

impl Default for Security {
    fn default() -> Self {
        Self { password_min_length: 12, link_existing_users: false }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Interface {
    /// Replaces the name of the product.
    pub application_name: String,
    pub support_url: String,
}

impl Interface {
    pub fn name(&self) -> &str {
        if self.application_name.is_empty() { PRODUCT } else { &self.application_name }
    }
}

impl Settings {
    pub async fn load(db: &impl ConnectionTrait) -> Result<Self, DbErr> {
        let rows = setting::Entity::find().all(db).await?;
        let groups = rows.into_iter().map(|row| (row.name, row.value)).collect();
        serde_json::from_value(serde_json::Value::Object(groups))
            .map_err(|error| DbErr::Custom(format!("invalid settings: {error}")))
    }

    pub async fn save(&self, db: &impl ConnectionTrait) -> Result<(), DbErr> {
        self.save_groups(db, |_| true).await
    }

    /// Saves some of the groups. Somebody else may be changing the others at the same time.
    pub async fn save_groups(
        &self,
        db: &impl ConnectionTrait,
        is_wanted: impl Fn(&str) -> bool,
    ) -> Result<(), DbErr> {
        let groups = serde_json::to_value(self).and_then(serde_json::from_value);
        let groups: serde_json::Map<String, serde_json::Value> =
            groups.expect("settings are a struct of plain data");
        let rows: Vec<_> = groups
            .into_iter()
            .filter(|(name, _)| is_wanted(name))
            .map(|(name, value)| setting::ActiveModel { name: Set(name), value: Set(value) })
            .collect();
        if rows.is_empty() {
            return Ok(());
        }
        setting::Entity::insert_many(rows)
            .on_conflict(
                OnConflict::column(setting::Column::Name)
                    .update_column(setting::Column::Value)
                    .to_owned(),
            )
            .exec(db)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A database that is never reached: every query fails.
    async fn nowhere() -> sea_orm::DatabaseConnection {
        let mut options = sea_orm::ConnectOptions::new("postgres://nobody@127.0.0.1:1/none");
        options.connect_lazy(true).acquire_timeout(std::time::Duration::from_millis(100));
        sea_orm::Database::connect(options).await.unwrap()
    }

    #[tokio::test]
    async fn saving_none_of_the_groups_needs_no_database() {
        let nowhere = nowhere().await;
        Settings::default().save_groups(&nowhere, |_| false).await.unwrap();
        assert!(Settings::default().save(&nowhere).await.is_err(), "the others do");
    }
}
