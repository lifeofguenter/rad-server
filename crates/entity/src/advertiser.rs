use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "advertisers")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub manager_id: i64,
    #[sea_orm(unique)]
    pub account_id: i64,
    #[sea_orm(column_type = "Text")]
    pub name: String,
    #[sea_orm(column_type = "Text")]
    pub contact: String,
    #[sea_orm(column_type = "Text")]
    pub email: String,
    /// Whether to send delivery reports, every `report_interval` days.
    pub report: bool,
    pub report_interval: i32,
    pub report_last_date: Option<Date>,
    /// Whether to send an email when a campaign starts or ends.
    pub report_status_changes: bool,
    /// Show at most one campaign of this advertiser on a page.
    pub one_campaign_per_page: bool,
    #[sea_orm(column_type = "Text")]
    pub comments: String,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "manager_id", to = "id")]
    pub manager: BelongsTo<super::manager::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
