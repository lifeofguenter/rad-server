//! Finds out the timezone of people, so that they do not have to choose it.

use std::convert::Infallible;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use chrono_tz::Tz;
use reoxide_entity::enums::AccountKind;
use reoxide_entity::{account, account_preference, advertiser, campaign, manager};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait,
    QueryFilter, QuerySelect, QueryTrait,
};
use serde_json::json;

use super::error::Error;
use crate::app::App;
use crate::preferences::{AllPreferences, TIMEZONE};

/// The timezone a browser says it is in, if there is such a timezone.
pub struct BrowserTimezone(pub Option<Tz>);

impl<S: Sync> FromRequestParts<S> for BrowserTimezone {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        let name = parts.headers.get("x-timezone").and_then(|name| name.to_str().ok());
        Ok(Self(name.and_then(|name| name.parse().ok())))
    }
}

/// Keeps the timezone an account already has.
pub async fn store(db: &impl ConnectionTrait, account_id: i64, timezone: Tz) -> Result<(), DbErr> {
    use account_preference::Column;
    let row = account_preference::ActiveModel {
        account_id: Set(account_id),
        name: Set(TIMEZONE.to_owned()),
        value: Set(json!(timezone)),
    };
    let keep = OnConflict::columns([Column::AccountId, Column::Name]).do_nothing().to_owned();
    account_preference::Entity::insert(row).on_conflict(keep).exec_without_returning(db).await?;
    Ok(())
}

/// Campaigns whose first and last day would change with the timezone of this account.
async fn has_dated_campaigns(
    db: &impl ConnectionTrait,
    account: &account::Model,
) -> Result<bool, DbErr> {
    let managers = manager::Entity::find().select_only().column(manager::Column::Id);
    let managers = if account.kind == AccountKind::Admin {
        let own = account_preference::Entity::find()
            .select_only()
            .column(account_preference::Column::AccountId)
            .filter(account_preference::Column::Name.eq(TIMEZONE));
        managers.filter(manager::Column::AccountId.not_in_subquery(own.into_query()))
    } else {
        managers.filter(manager::Column::AccountId.eq(account.id))
    };
    let advertisers = advertiser::Entity::find()
        .select_only()
        .column(advertiser::Column::Id)
        .filter(advertiser::Column::ManagerId.in_subquery(managers.into_query()));
    let has_dates = Condition::any()
        .add(campaign::Column::StartsAt.is_not_null())
        .add(campaign::Column::EndsAt.is_not_null());
    let dated = campaign::Entity::find()
        .filter(campaign::Column::AdvertiserId.in_subquery(advertisers.into_query()))
        .filter(has_dates);
    Ok(dated.count(db).await? > 0)
}

/// Takes the timezone of somebody who works as an account if nobody has chosen one for it yet,
/// neither there nor above. What was chosen never changes by itself, as campaign dates and the
/// days of statistics depend on it. The same goes for UTC once campaigns have dates.
pub async fn detect(
    app: &App,
    account: &account::Model,
    BrowserTimezone(timezone): BrowserTimezone,
) -> Result<(), Error> {
    // Advertisers and websites have the timezone of their manager.
    let has_own = matches!(account.kind, AccountKind::Admin | AccountKind::Manager);
    let Some(timezone) = timezone.filter(|_| has_own) else { return Ok(()) };
    let all = AllPreferences::load_for(&app.db, account.id).await?;
    if all.has_timezone(account.id) || has_dated_campaigns(&app.db, account).await? {
        return Ok(());
    }
    store(&app.db, account.id, timezone).await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(())
}
