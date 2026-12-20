//! Judges new conversions and adds the approved ones to the statistics.
//!
//! Rules from Revive's `deduplicateConversions` and `rejectEmptyVarConversions`.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use reoxide_entity::enums::{ConversionStatus, VariablePurpose};
use reoxide_entity::{ad_stat, conversion, conversion_value, tracker_variable};
use rust_decimal::Decimal;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, OnConflict};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr,
    EntityTrait, IntoActiveModel, JoinType, QueryFilter, QueryOrder, QuerySelect, TransactionTrait,
};

use crate::counter::is_refused;
use crate::settings::Settings;

/// Values come from the pages of advertisers, or from anybody who calls the address. What no
/// order is worth would only fill up the statistics.
const LARGEST_VALUE: i64 = 10_000_000_000;

/// Handles the conversions before `until`. Later ones may still receive values.
pub async fn process(
    db: &DatabaseConnection,
    settings: &Settings,
    until: DateTime<Utc>,
) -> Result<(), DbErr> {
    let open = conversion::Entity::find()
        .filter(conversion::Column::Processed.eq(false))
        .filter(conversion::Column::ConvertedAt.lt(until))
        .order_by_asc(conversion::Column::ConvertedAt)
        .order_by_asc(conversion::Column::Id)
        .all(db)
        .await?;
    for conversion in open {
        match process_one(db, settings, conversion.id).await {
            // Everything else still has to be done: prices, campaigns and priorities.
            Err(error) if is_refused(&error) => {
                tracing::error!(%error, id = conversion.id, "a conversion cannot be counted");
            }
            result => result?,
        }
    }
    Ok(())
}

async fn process_one(db: &DatabaseConnection, settings: &Settings, id: i64) -> Result<(), DbErr> {
    let db = db.begin().await?;
    // Someone may have changed its status in the meantime.
    let current = conversion::Entity::find_by_id(id).lock_exclusive().one(&db).await?;
    let Some(conversion) = current.filter(|conversion| !conversion.processed) else {
        return Ok(());
    };
    let variables = tracker_variable::Entity::find()
        .filter(tracker_variable::Column::TrackerId.eq(conversion.tracker_id))
        .order_by_asc(tracker_variable::Column::Id)
        .all(&db)
        .await?;
    let values = values(&db, conversion.id).await?;
    let verdict = judge(&db, &conversion, &variables, &values).await?;

    let mut judged = conversion.clone().into_active_model();
    judged.processed = Set(true);
    let mut status = conversion.status;
    if let Some((verdict, comment)) = verdict {
        status = verdict;
        judged.status = Set(verdict);
        judged.comment = Set(comment);
        judged.updated_at = Set(Utc::now());
    }
    if status == ConversionStatus::Approved {
        count(&db, settings, &conversion, &mut judged).await?;
    }
    judged.update(&db).await?;
    db.commit().await
}

async fn values(
    db: &impl ConnectionTrait,
    conversion_id: i64,
) -> Result<HashMap<i64, String>, DbErr> {
    let rows = conversion_value::Entity::find()
        .filter(conversion_value::Column::ConversionId.eq(conversion_id))
        .all(db)
        .await?;
    Ok(rows.into_iter().map(|row| (row.variable_id, row.value)).collect())
}

/// The status and comment a conversion gets because of its values, if any.
async fn judge(
    db: &impl ConnectionTrait,
    conversion: &conversion::Model,
    variables: &[tracker_variable::Model],
    values: &HashMap<i64, String>,
) -> Result<Option<(ConversionStatus, String)>, DbErr> {
    let value = |variable: &tracker_variable::Model| {
        values.get(&variable.id).filter(|value| !value.is_empty())
    };
    let missing = variables.iter().find(|v| v.reject_if_empty && value(v).is_none());
    if let Some(variable) = missing {
        let name = Some(&variable.description).filter(|name| !name.is_empty());
        let comment = format!("Rejected because {} is empty", name.unwrap_or(&variable.name));
        return Ok(Some((ConversionStatus::Disapproved, comment)));
    }
    for variable in variables.iter().filter(|variable| variable.is_unique) {
        let Some(value) = value(variable) else { continue };
        let window = Duration::seconds(variable.unique_window.into());
        let earlier = conversion::Entity::find()
            .join_rev(
                JoinType::InnerJoin,
                conversion_value::Entity::belongs_to(conversion::Entity)
                    .from(conversion_value::Column::ConversionId)
                    .to(conversion::Column::Id)
                    .into(),
            )
            .filter(conversion::Column::TrackerId.eq(conversion.tracker_id))
            .filter(conversion::Column::ConvertedAt.gt(conversion.converted_at - window))
            .filter(conversion::Column::ConvertedAt.lt(conversion.converted_at))
            .filter(conversion_value::Column::VariableId.eq(variable.id))
            .filter(conversion_value::Column::Value.eq(value))
            .order_by_asc(conversion::Column::ConvertedAt)
            .one(db)
            .await?;
        if let Some(earlier) = earlier {
            let comment = format!("Duplicate of conversion ID {}", earlier.id);
            return Ok(Some((ConversionStatus::Duplicate, comment)));
        }
    }
    Ok(None)
}

/// Adds a conversion to the statistics of its interval, and notes in `row` how much that was.
pub async fn count(
    db: &impl ConnectionTrait,
    settings: &Settings,
    conversion: &conversion::Model,
    row: &mut conversion::ActiveModel,
) -> Result<(), DbErr> {
    let (value, items) = worth(db, conversion).await?;
    add(db, settings, conversion, (1, value, items)).await?;
    row.counted = Set(true);
    row.counted_value = Set(value);
    row.counted_items = Set(items);
    Ok(())
}

/// Takes a conversion out of the statistics again: as much as was added, whatever has happened to
/// the variables of its tracker since.
pub async fn uncount(
    db: &impl ConnectionTrait,
    settings: &Settings,
    conversion: &conversion::Model,
    row: &mut conversion::ActiveModel,
) -> Result<(), DbErr> {
    let (value, items) = (conversion.counted_value, conversion.counted_items);
    add(db, settings, conversion, (-1, -value, -items)).await?;
    row.counted = Set(false);
    row.counted_value = Set(Decimal::ZERO);
    row.counted_items = Set(0);
    Ok(())
}

/// Basket value and number of items, from the values that are meant for them.
async fn worth(
    db: &impl ConnectionTrait,
    conversion: &conversion::Model,
) -> Result<(Decimal, i64), DbErr> {
    let values = values(db, conversion.id).await?;
    let with_purpose = tracker_variable::Entity::find()
        .filter(tracker_variable::Column::TrackerId.eq(conversion.tracker_id))
        .filter(tracker_variable::Column::Purpose.is_not_null())
        .all(db)
        .await?;
    let sum = |purpose: VariablePurpose| -> Decimal {
        with_purpose
            .iter()
            .filter(|variable| variable.purpose == Some(purpose))
            .filter_map(|variable| values.get(&variable.id)?.parse::<Decimal>().ok())
            .filter(|value| *value <= Decimal::from(LARGEST_VALUE))
            .sum()
    };
    let items = sum(VariablePurpose::NumItems).round().try_into().unwrap_or(0);
    Ok((sum(VariablePurpose::BasketValue), items))
}

async fn add(
    db: &impl ConnectionTrait,
    settings: &Settings,
    conversion: &conversion::Model,
    (conversions, basket_value, items): (i64, Decimal, i64),
) -> Result<(), DbErr> {
    let interval = settings.priority.interval();
    let row = ad_stat::ActiveModel {
        interval_start: Set(interval.bounds(conversion.converted_at).start),
        campaign_id: Set(conversion.campaign_id),
        banner_id: Set(conversion.banner_id),
        zone_id: Set(conversion.zone_id),
        conversions: Set(conversions),
        basket_value: Set(basket_value),
        items: Set(items),
        ..Default::default()
    };
    use ad_stat::Column::{
        BannerId, BasketValue, CampaignId, Conversions, IntervalStart, Items, Priced, ZoneId,
    };
    let mut add = OnConflict::columns([IntervalStart, BannerId, ZoneId, CampaignId]);
    for column in [Conversions, BasketValue, Items] {
        let new = Expr::col((Alias::new("excluded"), column));
        add.value(column, Expr::col((ad_stat::Entity, column)).add(new));
    }
    add.value(Priced, false);
    ad_stat::Entity::insert(row).on_conflict(add).exec_without_returning(db).await?;
    Ok(())
}
