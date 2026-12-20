use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::RevenueType;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "ad_stats")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub interval_start: DateTimeUtc,
    /// The campaign the banner was in at that time.
    #[sea_orm(primary_key, auto_increment = false)]
    pub campaign_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub banner_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub zone_id: i64,
    pub requests: i64,
    pub impressions: i64,
    pub clicks: i64,
    pub conversions: i64,
    #[sea_orm(column_type = "Decimal(Some((18, 4)))")]
    pub basket_value: Decimal,
    pub items: i64,
    #[sea_orm(column_type = "Decimal(Some((18, 6)))")]
    pub revenue: Decimal,
    /// Whether the revenue covers all the counts. New counts reset it.
    pub priced: bool,
    /// The price when the interval was completed. Without a rate, that has not happened yet.
    pub rate_type: Option<RevenueType>,
    #[sea_orm(column_type = "Decimal(Some((12, 4)))", nullable)]
    pub rate: Option<Decimal>,
}

impl ActiveModelBehavior for ActiveModel {}
