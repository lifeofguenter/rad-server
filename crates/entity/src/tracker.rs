use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::{ConversionStatus, TrackerKind, VariableMethod};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "trackers")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub advertiser_id: i64,
    #[sea_orm(column_type = "Text")]
    pub name: String,
    #[sea_orm(column_type = "Text")]
    pub description: String,
    /// Status of new conversions.
    pub status: ConversionStatus,
    pub kind: TrackerKind,
    pub view_window: i32,
    pub click_window: i32,
    /// Link new campaigns of the advertiser automatically.
    pub link_campaigns: bool,
    pub variable_method: VariableMethod,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "advertiser_id", to = "id")]
    pub advertiser: BelongsTo<super::advertiser::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
