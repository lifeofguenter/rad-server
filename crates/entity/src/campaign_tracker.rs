use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::ConversionStatus;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "campaign_trackers")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub campaign_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub tracker_id: i64,
    pub status: ConversionStatus,
}

impl ActiveModelBehavior for ActiveModel {}
