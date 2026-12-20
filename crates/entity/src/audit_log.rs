use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::AuditAction;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "audit_log")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub at: DateTimeUtc,
    pub user_id: Option<i64>,
    #[sea_orm(column_type = "Text")]
    pub username: String,
    pub account_id: i64,
    pub advertiser_account_id: Option<i64>,
    pub website_account_id: Option<i64>,
    pub action: AuditAction,
    #[sea_orm(column_type = "Text")]
    pub context: String,
    pub context_id: i64,
    pub parent_id: Option<i64>,
    #[sea_orm(column_type = "JsonBinary")]
    pub details: Json,
}

impl ActiveModelBehavior for ActiveModel {}
