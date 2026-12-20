use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "conversion_values")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub conversion_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub variable_id: i64,
    #[sea_orm(column_type = "Text")]
    pub value: String,
}

impl ActiveModelBehavior for ActiveModel {}
