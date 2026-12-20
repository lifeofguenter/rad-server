use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "variable_websites")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub variable_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub website_id: i64,
    pub visible: bool,
}

impl ActiveModelBehavior for ActiveModel {}
