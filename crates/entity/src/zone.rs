use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::ZoneKind;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "zones")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub website_id: i64,
    #[sea_orm(column_type = "Text")]
    pub name: String,
    #[sea_orm(column_type = "Text")]
    pub description: String,
    pub kind: ZoneKind,
    /// Empty for any size.
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// Zone to use when this one has no ad to show.
    pub chain_zone_id: Option<i64>,
    #[sea_orm(column_type = "Text")]
    pub prepend: String,
    #[sea_orm(column_type = "Text")]
    pub append: String,
    /// Add `prepend` and `append` even if no ad is shown.
    pub append_always: bool,
    pub total_cap: i32,
    pub session_cap: i32,
    pub block_seconds: i32,
    pub show_capped_without_cookie: bool,
    #[sea_orm(column_type = "Text")]
    pub comments: String,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "website_id", to = "id")]
    pub website: BelongsTo<super::website::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
