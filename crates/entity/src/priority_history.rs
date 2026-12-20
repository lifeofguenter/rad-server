use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "priority_history")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub interval_start: DateTimeUtc,
    pub banner_id: i64,
    pub zone_id: i64,
    pub required: f64,
    pub requested: f64,
    pub to_be_delivered: bool,
    pub priority: f64,
    pub factor: f64,
    pub factor_limited: bool,
    pub traffic_fraction: Option<f64>,
    pub created_at: DateTimeUtc,
    pub expired_at: Option<DateTimeUtc>,
}

impl ActiveModelBehavior for ActiveModel {}
