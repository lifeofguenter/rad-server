use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::{CampaignStatus, RevenueType};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "campaigns")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub advertiser_id: i64,
    #[sea_orm(column_type = "Text")]
    pub name: String,
    pub status: CampaignStatus,
    /// -2 remnant by eCPM, -1 override, 0 remnant, 1 to 10 contract.
    pub priority: i16,
    pub weight: i32,
    pub target_impressions: Option<i64>,
    pub target_clicks: Option<i64>,
    pub target_conversions: Option<i64>,
    pub daily_impressions: Option<i64>,
    pub daily_clicks: Option<i64>,
    pub daily_conversions: Option<i64>,
    #[sea_orm(column_type = "Decimal(Some((12, 4)))", nullable)]
    pub revenue: Option<Decimal>,
    pub revenue_type: Option<RevenueType>,
    /// Kept up to date by maintenance.
    pub ecpm: f64,
    pub starts_at: Option<DateTimeUtc>,
    pub ends_at: Option<DateTimeUtc>,
    pub total_cap: i32,
    pub session_cap: i32,
    pub block_seconds: i32,
    pub show_capped_without_cookie: bool,
    /// Show all banners of the campaign together on a page.
    pub companion: bool,
    /// Hide the advertiser and the campaign name from websites.
    pub anonymous: bool,
    /// Seconds after a view or click in which a conversion counts.
    pub view_window: i32,
    pub click_window: i32,
    #[sea_orm(column_type = "Text")]
    pub comments: String,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "advertiser_id", to = "id")]
    pub advertiser: BelongsTo<super::advertiser::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
