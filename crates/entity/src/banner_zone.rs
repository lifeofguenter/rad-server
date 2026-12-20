use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "banner_zones")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub banner_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub zone_id: i64,
    pub priority: f64,
    pub priority_factor: f64,
    pub to_be_delivered: bool,
    #[sea_orm(belongs_to, from = "banner_id", to = "id")]
    pub banner: BelongsTo<super::banner::Entity>,
    #[sea_orm(belongs_to, from = "zone_id", to = "id")]
    pub zone: BelongsTo<super::zone::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
