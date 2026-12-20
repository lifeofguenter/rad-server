use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "video_stats")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub interval_start: DateTimeUtc,
    #[sea_orm(primary_key, auto_increment = false)]
    pub campaign_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub banner_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub zone_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub event: String,
    pub count: i64,
}

impl ActiveModelBehavior for ActiveModel {}
