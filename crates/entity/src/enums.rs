//! Enumerations stored as text.

use sea_orm::FromJsonQueryResult;
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use reoxide_core::targeting::Rule;
use ts_rs::TS;

macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$variant_meta:meta])* $variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum, Serialize,
            Deserialize, TS,
        )]
        #[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
        #[serde(rename_all = "snake_case")]
        #[ts(export)]
        pub enum $name { $($(#[$variant_meta])* $variant),+ }
    };
}

text_enum!(AccountKind { Admin, Manager, Advertiser, Website });

text_enum!(ManagerStatus { Active, Paused, Inactive });

text_enum!(
    /// Only running campaigns are delivered.
    CampaignStatus {
        Running,
        Paused,
        /// Waits for its start date.
        Awaiting,
        /// Reached a target or its end date.
        Expired,
        /// Has neither a weight nor a target, so it cannot deliver.
        Inactive,
    }
);

text_enum!(BannerStatus { Running, Paused });

text_enum!(BannerKind {
    /// Uploaded image.
    Image,
    ExternalImage,
    Html,
    /// Uploaded HTML5 archive, shown in a frame.
    Html5,
    Text,
    VideoInline,
    VideoOverlay,
});

text_enum!(ZoneKind { Banner, Interstitial, Popup, Text, Email, VideoInline, VideoOverlay });

text_enum!(RevenueType { Cpm, Cpc, Cpa, Tenancy });

impl From<RevenueType> for reoxide_core::ecpm::RevenueType {
    fn from(value: RevenueType) -> Self {
        match value {
            RevenueType::Cpm => Self::Cpm,
            RevenueType::Cpc => Self::Cpc,
            RevenueType::Cpa => Self::Cpa,
            RevenueType::Tenancy => Self::Tenancy,
        }
    }
}

text_enum!(
    /// Only approved conversions are part of the statistics.
    ConversionStatus { Ignored, Pending, OnHold, Approved, Disapproved, Duplicate }
);

text_enum!(ConversionAction { View, Click });

text_enum!(TrackerKind { Sale, Lead, Signup });

text_enum!(
    /// How a conversion tag reads the values of its variables from the page.
    VariableMethod { Default, Js, Dom, Custom }
);

text_enum!(VariableType { Numeric, String, Date });

text_enum!(VariablePurpose { BasketValue, NumItems, PostCode });

text_enum!(MaintenanceKind { Statistics, Priority });

text_enum!(AuditAction { Create, Update, Delete });

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, FromJsonQueryResult)]
pub struct Rules(pub Vec<Rule>);

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, EnumIter, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Permission {
    BannerActivate,
    BannerDeactivate,
    BannerAdd,
    BannerEdit,
    ZoneAdd,
    ZoneDelete,
    ZoneEdit,
    ZoneInvocation,
    ZoneLink,
    /// May manage the users of the account.
    SuperAccount,
    UserLogAccess,
    ManagerDelete,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, FromJsonQueryResult)]
pub struct Permissions(pub Vec<Permission>);
