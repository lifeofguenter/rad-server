use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::{VariablePurpose, VariableType};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "tracker_variables")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub tracker_id: i64,
    #[sea_orm(column_type = "Text")]
    pub name: String,
    #[sea_orm(column_type = "Text")]
    pub description: String,
    pub data_type: VariableType,
    pub purpose: Option<VariablePurpose>,
    pub reject_if_empty: bool,
    /// Reject conversions that repeat a value within `unique_window` seconds.
    pub is_unique: bool,
    pub unique_window: i32,
    #[sea_orm(column_type = "Text")]
    pub code: String,
    /// Hide the variable from websites, unless `variable_websites` says otherwise.
    pub hidden: bool,
}

impl ActiveModelBehavior for ActiveModel {}
