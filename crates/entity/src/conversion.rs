use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::{ConversionAction, ConversionStatus};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "conversions")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique)]
    pub key: Uuid,
    pub tracker_id: i64,
    /// The campaign the banner was in at that time.
    pub campaign_id: i64,
    pub banner_id: i64,
    pub zone_id: i64,
    pub converted_at: DateTimeUtc,
    pub action_at: DateTimeUtc,
    pub action: ConversionAction,
    pub window_seconds: i32,
    pub status: ConversionStatus,
    #[sea_orm(column_type = "Text")]
    pub comment: String,
    #[sea_orm(column_type = "Text")]
    pub ip: String,
    /// Code of the country, if it was known.
    #[sea_orm(column_type = "Text")]
    pub country: String,
    #[sea_orm(column_type = "Text")]
    pub language: String,
    #[sea_orm(column_type = "Text")]
    pub host: String,
    #[sea_orm(column_type = "Text")]
    pub browser: String,
    #[sea_orm(column_type = "Text")]
    pub os: String,
    /// Checked by maintenance.
    pub processed: bool,
    /// Part of the statistics, with this basket value and number of items.
    pub counted: bool,
    #[sea_orm(column_type = "Decimal(Some((18, 4)))")]
    pub counted_value: Decimal,
    pub counted_items: i64,
    pub updated_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
