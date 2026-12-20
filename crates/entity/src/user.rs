use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "users")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(column_type = "Text", unique)]
    pub username: String,
    #[sea_orm(column_type = "Text")]
    pub name: String,
    #[sea_orm(column_type = "Text")]
    pub email: String,
    #[sea_orm(column_type = "Text", nullable)]
    #[serde(skip)]
    pub password_hash: Option<String>,
    pub default_account_id: Option<i64>,
    #[sea_orm(column_type = "Text")]
    pub comments: String,
    pub active: bool,
    pub created_at: DateTimeUtc,
    pub last_login_at: Option<DateTimeUtc>,
    /// What authenticators know the user by.
    #[sea_orm(unique)]
    pub handle: Uuid,
    /// Goes up with every change of the second factor.
    pub factors_version: i64,
}

impl ActiveModelBehavior for ActiveModel {}
