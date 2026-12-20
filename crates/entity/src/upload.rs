use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

/// What is in the bucket for uploaded files. The files themselves are only there.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "uploads")]
pub struct Model {
    /// A file, or the directory of an HTML5 archive.
    #[sea_orm(primary_key, auto_increment = false)]
    pub path: String,
    /// Since when no banner is known to use it. New ones begin like this.
    pub unused_since: Option<DateTimeUtc>,
}

impl ActiveModelBehavior for ActiveModel {}
