use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "tracker_append_codes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub tracker_id: i64,
    pub position: i32,
    #[sea_orm(column_type = "Text")]
    pub code: String,
    pub paused: bool,
}

impl ActiveModelBehavior for ActiveModel {}
