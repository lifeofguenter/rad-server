//! Preferences of accounts. A website or advertiser inherits from its manager, and a manager from
//! the administrator. Names and defaults are those of Revive's `OA_Preferences`.

use std::collections::HashMap;

use chrono_tz::Tz;
use reoxide_entity::enums::{AccountKind, ConversionStatus, TrackerKind};
use reoxide_entity::{account, account_preference, advertiser, manager, website};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

pub const TIMEZONE: &str = "timezone";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StatisticsColumn {
    Requests,
    Impressions,
    Clicks,
    Ctr,
    Conversions,
    PendingConversions,
    ImpressionSr,
    ClickSr,
    Revenue,
    BasketValue,
    Items,
    Ecpm,
    Ecpc,
    Ecps,
}

impl StatisticsColumn {
    pub fn label(self) -> &'static str {
        match self {
            Self::Requests => "Requests",
            Self::Impressions => "Impressions",
            Self::Clicks => "Clicks",
            Self::Ctr => "CTR",
            Self::Conversions => "Conversions",
            Self::PendingConversions => "Pending conversions",
            Self::ImpressionSr => "Impression SR",
            Self::ClickSr => "Click SR",
            Self::Revenue => "Revenue",
            Self::BasketValue => "Basket value",
            Self::Items => "Number of items",
            Self::Ecpm => "eCPM",
            Self::Ecpc => "eCPC",
            Self::Ecps => "eCPS",
        }
    }

    pub fn needs_conversions(self) -> bool {
        matches!(
            self,
            Self::Conversions
                | Self::PendingConversions
                | Self::ImpressionSr
                | Self::ClickSr
                | Self::BasketValue
                | Self::Items
                | Self::Ecps
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Preferences {
    #[ts(type = "string")]
    pub timezone: Tz,
    pub default_banner_image_url: String,
    pub default_banner_destination_url: String,
    pub default_banner_weight: i32,
    pub default_campaign_weight: i32,
    pub warn_email_admin: bool,
    pub warn_email_admin_impression_limit: i64,
    pub warn_email_admin_day_limit: i64,
    pub warn_email_manager: bool,
    pub warn_email_manager_impression_limit: i64,
    pub warn_email_manager_day_limit: i64,
    pub warn_email_advertiser: bool,
    pub warn_email_advertiser_impression_limit: i64,
    pub warn_email_advertiser_day_limit: i64,
    pub contract_ecpm_enabled: bool,
    pub tracker_default_status: ConversionStatus,
    pub tracker_default_kind: TrackerKind,
    pub tracker_link_campaigns: bool,
    pub week_start_day: u8,
    pub percentage_decimals: u8,
    pub show_entity_id: bool,
    pub hide_inactive: bool,
    /// Columns of the statistics, in order.
    pub statistics_columns: Vec<StatisticsColumn>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            timezone: Tz::UTC,
            default_banner_image_url: String::new(),
            default_banner_destination_url: String::new(),
            default_banner_weight: 1,
            default_campaign_weight: 1,
            warn_email_admin: true,
            warn_email_admin_impression_limit: 100,
            warn_email_admin_day_limit: 1,
            warn_email_manager: true,
            warn_email_manager_impression_limit: 100,
            warn_email_manager_day_limit: 1,
            warn_email_advertiser: true,
            warn_email_advertiser_impression_limit: 100,
            warn_email_advertiser_day_limit: 1,
            contract_ecpm_enabled: false,
            tracker_default_status: ConversionStatus::Approved,
            tracker_default_kind: TrackerKind::Sale,
            tracker_link_campaigns: false,
            week_start_day: 1,
            percentage_decimals: 2,
            show_entity_id: false,
            hide_inactive: false,
            statistics_columns: {
                use StatisticsColumn::*;
                vec![Impressions, Clicks, Ctr, Revenue, Ecpm]
            },
        }
    }
}

impl Preferences {
    pub async fn load(db: &impl ConnectionTrait, account_id: i64) -> Result<Self, DbErr> {
        Ok(AllPreferences::load_for(db, account_id).await?.of(account_id))
    }
}

/// The preferences of all accounts, for jobs that deal with many of them.
#[derive(Debug, Default)]
pub struct AllPreferences {
    own: HashMap<i64, Map<String, Value>>,
    parents: HashMap<i64, i64>,
    admin: Option<i64>,
}

impl AllPreferences {
    pub async fn load(db: &impl ConnectionTrait) -> Result<Self, DbErr> {
        let mut all = Self::default();
        for row in account_preference::Entity::find().all(db).await? {
            all.own.entry(row.account_id).or_default().insert(row.name, row.value);
        }
        let admin = account::Entity::find()
            .filter(account::Column::Kind.eq(AccountKind::Admin))
            .one(db)
            .await?;
        all.admin = admin.map(|account| account.id);
        let managers: HashMap<i64, i64> = manager::Entity::find()
            .all(db)
            .await?
            .into_iter()
            .map(|manager| (manager.id, manager.account_id))
            .collect();
        let advertisers = advertiser::Entity::find().all(db).await?;
        let advertisers = advertisers.iter().map(|row| (row.account_id, row.manager_id));
        let websites = website::Entity::find().all(db).await?;
        let websites = websites.iter().map(|row| (row.account_id, row.manager_id));
        for (account_id, manager_id) in advertisers.chain(websites) {
            all.parents.extend(managers.get(&manager_id).map(|manager| (account_id, *manager)));
        }
        Ok(all)
    }

    /// Only what matters for one account.
    pub async fn load_for(db: &impl ConnectionTrait, account_id: i64) -> Result<Self, DbErr> {
        let mut found = Self::default();
        let admin = account::Entity::find()
            .filter(account::Column::Kind.eq(AccountKind::Admin))
            .one(db)
            .await?;
        found.admin = admin.map(|account| account.id);
        let advertiser = advertiser::Entity::find()
            .filter(advertiser::Column::AccountId.eq(account_id))
            .find_also_related(manager::Entity)
            .one(db)
            .await?;
        let manager = match advertiser {
            Some((_, manager)) => manager,
            None => {
                let website = website::Entity::find()
                    .filter(website::Column::AccountId.eq(account_id))
                    .find_also_related(manager::Entity)
                    .one(db)
                    .await?;
                website.and_then(|(_, manager)| manager)
            }
        };
        found.parents.extend(manager.map(|manager| (account_id, manager.account_id)));
        let accounts = [found.admin, found.parents.get(&account_id).copied(), Some(account_id)];
        let rows = account_preference::Entity::find()
            .filter(account_preference::Column::AccountId.is_in(accounts.into_iter().flatten()))
            .all(db)
            .await?;
        for row in rows {
            found.own.entry(row.account_id).or_default().insert(row.name, row.value);
        }
        Ok(found)
    }

    /// The account's own preferences on top of the inherited ones.
    pub fn of(&self, account_id: i64) -> Preferences {
        let parent = self.parents.get(&account_id).copied();
        self.merge(account_id, [self.admin, parent, Some(account_id)])
    }

    /// What the account would have without any of its own.
    pub fn inherited_by(&self, account_id: i64) -> Preferences {
        let parent = self.parents.get(&account_id).copied();
        self.merge(account_id, [self.admin.filter(|admin| *admin != account_id), parent, None])
    }

    /// Whether somebody has chosen the timezone of the account, there or above.
    pub fn has_timezone(&self, account_id: i64) -> bool {
        self.chose_timezone(account_id) || self.inherits_timezone(account_id)
    }

    /// Whether somebody has chosen a timezone for the accounts above.
    pub fn inherits_timezone(&self, account_id: i64) -> bool {
        let above = [self.admin, self.parents.get(&account_id).copied()];
        above.into_iter().flatten().any(|id| id != account_id && self.chose_timezone(id))
    }

    fn chose_timezone(&self, account_id: i64) -> bool {
        self.own.get(&account_id).is_some_and(|own| own.contains_key(TIMEZONE))
    }

    fn merge(&self, account_id: i64, accounts: [Option<i64>; 3]) -> Preferences {
        let mut merged = Map::new();
        for account in accounts.into_iter().flatten() {
            merged.extend(self.own.get(&account).cloned().unwrap_or_default());
        }
        // One value that no longer fits must not cost the others.
        loop {
            match Preferences::deserialize(&Value::Object(merged.clone())) {
                Ok(preferences) => return preferences,
                Err(error) => {
                    let names: Vec<String> = merged.keys().cloned().collect();
                    let is_bad = |name: &String| {
                        let single = Map::from_iter([(name.clone(), merged[name].clone())]);
                        Preferences::deserialize(&Value::Object(single)).is_err()
                    };
                    let Some(name) = names.into_iter().find(is_bad) else {
                        return Preferences::default();
                    };
                    tracing::error!(account_id, name, %error, "invalid preference");
                    merged.remove(&name);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn statistics_columns_have_labels_and_know_what_they_need() {
        use StatisticsColumn::*;
        let all = [
            Requests,
            Impressions,
            Clicks,
            Ctr,
            Conversions,
            PendingConversions,
            ImpressionSr,
            ClickSr,
            Revenue,
            BasketValue,
            Items,
            Ecpm,
            Ecpc,
            Ecps,
        ];
        assert_eq!(
            all.map(StatisticsColumn::label),
            [
                "Requests",
                "Impressions",
                "Clicks",
                "CTR",
                "Conversions",
                "Pending conversions",
                "Impression SR",
                "Click SR",
                "Revenue",
                "Basket value",
                "Number of items",
                "eCPM",
                "eCPC",
                "eCPS",
            ]
        );
        let with_conversions: Vec<_> = all.into_iter().filter(|c| c.needs_conversions()).collect();
        assert_eq!(
            with_conversions,
            [Conversions, PendingConversions, ImpressionSr, ClickSr, BasketValue, Items, Ecps]
        );
    }

    #[test]
    fn a_value_that_no_longer_fits_costs_only_itself() {
        let own = Map::from_iter([
            ("timezone".to_owned(), json!("Mars/Base")),
            ("week_start_day".to_owned(), json!(0)),
        ]);
        let all = AllPreferences { own: HashMap::from([(7, own)]), ..AllPreferences::default() };
        let preferences = all.of(7);
        assert_eq!((preferences.timezone, preferences.week_start_day), (Tz::UTC, 0));
    }
}
