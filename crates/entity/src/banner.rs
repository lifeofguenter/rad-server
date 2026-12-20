use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::{BannerKind, BannerStatus, Rules};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "banners")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub campaign_id: i64,
    pub kind: BannerKind,
    #[sea_orm(column_type = "Text")]
    pub name: String,
    pub status: BannerStatus,
    pub weight: i32,
    pub width: i32,
    pub height: i32,
    /// Path in the bucket, as in `uploads`. For HTML5 banners the directory of the archive.
    #[sea_orm(column_type = "Text")]
    pub file: String,
    /// Path of an uploaded video. `file` is the image shown above it then.
    #[sea_orm(column_type = "Text")]
    pub video_file: String,
    #[sea_orm(column_type = "Text")]
    pub image_url: String,
    #[sea_orm(column_type = "Text")]
    pub html: String,
    /// Third party ad server the HTML comes from, to insert click tracking its way.
    #[sea_orm(column_type = "Text")]
    pub ad_server: String,
    #[sea_orm(column_type = "Text")]
    pub click_url: String,
    #[sea_orm(column_type = "Text")]
    pub target: String,
    #[sea_orm(column_type = "Text")]
    pub alt: String,
    /// The text of a text banner, or the text below an image.
    #[sea_orm(column_type = "Text")]
    pub body: String,
    #[sea_orm(column_type = "Text")]
    pub keywords: String,
    #[sea_orm(column_type = "Text")]
    pub prepend: String,
    #[sea_orm(column_type = "Text")]
    pub append: String,
    pub iframe_friendly: bool,
    #[sea_orm(column_type = "JsonBinary")]
    pub rules: Rules,
    pub rules_changed_at: Option<DateTimeUtc>,
    #[sea_orm(column_type = "JsonBinary", nullable)]
    pub video: Option<Json>,
    pub total_cap: i32,
    pub session_cap: i32,
    pub block_seconds: i32,
    /// Priority when selected without a zone.
    pub direct_priority: f64,
    #[sea_orm(column_type = "Text")]
    pub comments: String,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "campaign_id", to = "id")]
    pub campaign: BelongsTo<super::campaign::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
