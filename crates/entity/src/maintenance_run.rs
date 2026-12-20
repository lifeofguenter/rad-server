use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::MaintenanceKind;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "maintenance_runs")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub kind: MaintenanceKind,
    pub started_at: DateTimeUtc,
    pub ended_at: Option<DateTimeUtc>,
    pub updated_to: Option<DateTimeUtc>,
    #[sea_orm(column_type = "Text")]
    pub error: String,
}

impl ActiveModelBehavior for ActiveModel {}
