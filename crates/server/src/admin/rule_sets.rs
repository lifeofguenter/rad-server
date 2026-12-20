//! Delivery rules of banners, and named sets of rules that banners can refer to.

use std::collections::HashSet;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use reoxide_core::targeting::{Condition, Logical, Rule, Targeting};
use reoxide_entity::enums::Rules;
use reoxide_entity::{advertiser, banner, campaign, rule_set, website};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ActiveValue::Unchanged, ColumnTrait, ConnectionTrait,
    DbErr, EntityTrait, IntoActiveModel, NotSet, QueryFilter, QueryOrder, QuerySelect, QueryTrait,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use validator::Validate;

use super::access::{Actor, Owner};
use super::audit::{self, Subject};
use super::banners;
use super::campaigns::{Caps, set_caps};
use super::error::{Error, Valid};
use super::{Created, trimmed};
use crate::app::App;

const MAX_RULES: usize = 200;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/rule-sets", get(list).post(create))
        .route("/rule-sets/{id}", get(show).put(update).delete(delete))
        .route("/rule-sets/{id}/rules", put(update_rules))
        .route("/rule-sets/{id}/copies", post(copy))
        .route("/banners/{id}/rules", get(banner_rules).put(update_banner_rules))
        .route("/banners/{id}/rules/copies", post(copy_banner_rules))
}

#[derive(Debug, Clone, Deserialize, Validate, TS)]
#[ts(export)]
pub struct RuleSetForm {
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(min = 1, max = 255))]
    pub name: String,
    #[validate(length(max = 10000))]
    pub description: String,
    #[validate(length(max = 10000))]
    pub comments: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct RuleSetView {
    pub id: i64,
    /// Empty for rule sets of all websites.
    pub website_id: Option<i64>,
    pub website: Option<String>,
    pub name: String,
    pub description: String,
    pub comments: String,
    pub rules: Vec<Rule>,
    /// Banners that refer to this set.
    pub used_by: usize,
}

#[derive(Debug, Deserialize)]
pub struct Filter {
    website_id: Option<i64>,
}

/// Rule sets a list of rules refers to.
fn references(rules: &[Rule]) -> impl Iterator<Item = i64> + '_ {
    rules.iter().flat_map(Rule::rule_sets).copied()
}

/// Banners of a manager that refer to rule sets, with their rules.
async fn referring_banners(
    db: &impl ConnectionTrait,
    manager_id: i64,
) -> Result<Vec<(i64, Rules)>, DbErr> {
    let campaigns = campaign::Entity::find()
        .select_only()
        .column(campaign::Column::Id)
        .inner_join(advertiser::Entity)
        .filter(advertiser::Column::ManagerId.eq(manager_id))
        .into_query();
    let banners: Vec<(i64, Rules)> = banner::Entity::find()
        .select_only()
        .columns([banner::Column::Id, banner::Column::Rules])
        .filter(banner::Column::CampaignId.in_subquery(campaigns))
        .filter(banner::Column::RulesChangedAt.is_not_null())
        .into_tuple()
        .all(db)
        .await?;
    let refers = |(_, rules): &(i64, Rules)| references(&rules.0).next().is_some();
    Ok(banners.into_iter().filter(refers).collect())
}

/// Takes the sets of a website out of all rules before it is deleted, as they go with it.
pub async fn forget_sets_of_website(
    db: &impl ConnectionTrait,
    actor: &Actor,
    website: &website::Model,
) -> Result<(), Error> {
    let sets: Vec<i64> = rule_set::Entity::find()
        .select_only()
        .column(rule_set::Column::Id)
        .filter(rule_set::Column::WebsiteId.eq(website.id))
        .into_tuple()
        .all(db)
        .await?;
    forget_sets(db, actor, website.manager_id, &sets).await
}

/// Banners lose the rules that refer to a deleted set, as they do in Revive.
async fn forget_sets(
    db: &impl ConnectionTrait,
    actor: &Actor,
    manager_id: i64,
    sets: &[i64],
) -> Result<(), Error> {
    if sets.is_empty() {
        return Ok(());
    }
    let now = Utc::now();
    for (id, rules) in referring_banners(db, manager_id).await? {
        if let Some(rules) = without_sets(&rules.0, sets) {
            save_rules(db, actor, id, rules, None, now).await?;
        }
    }
    Ok(())
}

/// All sets of the manager, or those that apply to one website.
async fn list(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(filter): Query<Filter>,
) -> Result<Json<Vec<RuleSetView>>, Error> {
    let manager_id = actor.manager()?;
    let mut sets = rule_set::Entity::find().filter(rule_set::Column::ManagerId.eq(manager_id));
    if let Some(website_id) = filter.website_id {
        sets = sets.filter(rule_set::Column::WebsiteId.eq(website_id));
    }
    let sets = sets.order_by_asc(rule_set::Column::Name).all(&app.db).await?;
    let websites =
        website::Entity::find().filter(website::Column::ManagerId.eq(manager_id)).all(&app.db);
    let websites = websites.await?;
    let banners = referring_banners(&app.db, manager_id).await?;
    let view = |row: rule_set::Model| RuleSetView {
        id: row.id,
        website: websites
            .iter()
            .find(|website| Some(website.id) == row.website_id)
            .map(|website| website.name.clone()),
        website_id: row.website_id,
        name: row.name,
        description: row.description,
        comments: row.comments,
        rules: row.rules.0,
        used_by: banners
            .iter()
            .filter(|(_, rules)| references(&rules.0).any(|id| id == row.id))
            .count(),
    };
    Ok(Json(sets.into_iter().map(view).collect()))
}

async fn show(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<RuleSetView>, Error> {
    let row = actor.rule_set(&app.db, id).await?;
    let website = match row.website_id {
        Some(id) => Some(actor.website(&app.db, id).await?.row.name),
        None => None,
    };
    let banners = referring_banners(&app.db, row.manager_id).await?;
    let used_by = banners.iter().filter(|(_, rules)| references(&rules.0).any(|x| x == id));
    Ok(Json(RuleSetView {
        used_by: used_by.count(),
        id,
        website_id: row.website_id,
        website,
        name: row.row.name,
        description: row.row.description,
        comments: row.row.comments,
        rules: row.row.rules.0,
    }))
}

fn subject(row: &rule_set::Model, owner: Owner) -> Subject {
    Subject { context: "rule_set", id: row.id, parent_id: row.website_id, owner }
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct NewRuleSet {
    pub website_id: Option<i64>,
    #[serde(flatten)]
    #[validate(nested)]
    pub form: RuleSetForm,
}

async fn create(
    State(app): State<Arc<App>>,
    actor: Actor,
    Valid(new): Valid<NewRuleSet>,
) -> Result<Json<Created>, Error> {
    let manager_id = actor.manager()?;
    if let Some(id) = new.website_id {
        actor.website(&app.db, id).await?;
    }
    let db = app.db.begin().await?;
    let row = rule_set::ActiveModel {
        manager_id: Set(manager_id),
        website_id: Set(new.website_id),
        name: Set(new.form.name),
        description: Set(new.form.description),
        comments: Set(new.form.comments),
        ..Default::default()
    };
    let row = row.insert(&db).await?;
    let owner = actor.rule_set(&db, row.id).await?.owner;
    audit::record(&db, &actor, subject(&row, owner), None, Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(Created { id: row.id }))
}

async fn update(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<RuleSetForm>,
) -> Result<StatusCode, Error> {
    let before = actor.rule_set(&app.db, id).await?;
    let db = app.db.begin().await?;
    let row = rule_set::ActiveModel {
        id: Unchanged(id),
        name: Set(form.name),
        description: Set(form.description),
        comments: Set(form.comments),
        updated_at: Set(Utc::now()),
        ..Default::default()
    };
    let row = row.update(&db).await?;
    audit::record(&db, &actor, subject(&row, before.owner), Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Makes sure that delivery can work with the rules. A banner with broken rules is never shown.
fn check(rules: &[Rule]) -> Result<(), Error> {
    if rules.len() > MAX_RULES {
        return Err(Error::field("rules", format!("At most {MAX_RULES} rules")));
    }
    for (index, rule) in rules.iter().enumerate() {
        // Whether the sets exist is up to the caller.
        let any_set = |_| Some(Arc::default());
        if let Err(error) = Targeting::new(std::slice::from_ref(rule), any_set) {
            return Err(Error::field("rules", format!("Rule {}: {error}", index + 1)));
        }
        let is_empty = match &rule.condition {
            Condition::Country { values, .. }
            | Condition::Continent { values, .. }
            | Condition::Language { values, .. }
            | Condition::Subdivision1 { values, .. }
            | Condition::Subdivision2 { values, .. }
            | Condition::City { values, .. }
            | Condition::UsMetro { values, .. }
            | Condition::ConnectionType { values, .. }
            | Condition::Hostname { values, .. }
            | Condition::RegistrableDomain { values, .. } => values.is_empty(),
            Condition::Day { values, .. } | Condition::Hour { values, .. } => values.is_empty(),
            Condition::RuleSet { ids, .. } => ids.is_empty(),
            _ => false,
        };
        if is_empty {
            return Err(Error::field("rules", format!("Rule {}: nothing is chosen", index + 1)));
        }
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RuleList {
    pub rules: Vec<Rule>,
}

async fn update_rules(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(form): Json<RuleList>,
) -> Result<StatusCode, Error> {
    let before = actor.rule_set(&app.db, id).await?;
    check(&form.rules)?;
    if references(&form.rules).next().is_some() {
        return Err(Error::field("rules", "Rule sets cannot contain rule sets"));
    }
    if before.rules.0 == form.rules {
        return Ok(StatusCode::NO_CONTENT);
    }
    let db = app.db.begin().await?;
    let now = Utc::now();
    let row = rule_set::ActiveModel {
        id: Unchanged(id),
        rules: Set(Rules(form.rules)),
        rules_changed_at: Set(Some(now)),
        updated_at: Set(now),
        ..Default::default()
    };
    let row = row.update(&db).await?;
    audit::record(&db, &actor, subject(&row, before.owner), Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    actor.manager_who_deletes()?;
    let before = actor.rule_set(&app.db, id).await?;
    let db = app.db.begin().await?;
    forget_sets(&db, &actor, before.manager_id, &[id]).await?;
    audit::record(&db, &actor, subject(&before, before.owner), Some(&before.row), None).await?;
    rule_set::Entity::delete_by_id(id).exec(&db).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

/// The rules without any reference to these sets. `None` if there was none.
fn without_sets(rules: &[Rule], sets: &[i64]) -> Option<Vec<Rule>> {
    if !references(rules).any(|id| sets.contains(&id)) {
        return None;
    }
    let mut kept = Vec::new();
    let mut starts_group = false;
    for rule in rules {
        let mut rule = rule.clone();
        starts_group |= rule.logical == Logical::Or;
        if let Condition::RuleSet { ids, .. } = &mut rule.condition {
            ids.retain(|id| !sets.contains(id));
            if ids.is_empty() {
                continue;
            }
        }
        // The next rule takes over from one that is gone, or it would join the group before.
        if std::mem::take(&mut starts_group) {
            rule.logical = Logical::Or;
        }
        kept.push(rule);
    }
    Some(kept)
}

async fn copy(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Created>, Error> {
    let original = actor.rule_set(&app.db, id).await?;
    let db = app.db.begin().await?;
    let mut row = original.row.clone().into_active_model().reset_all();
    row.id = NotSet;
    row.name = Set(format!("Copy of {}", original.name));
    row.updated_at = Set(Utc::now());
    let row = row.insert(&db).await?;
    audit::record(&db, &actor, subject(&row, original.owner), None, Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(Created { id: row.id }))
}

// Rules of banners

#[derive(Debug, Serialize, Deserialize, Validate, TS)]
#[ts(export)]
pub struct BannerRules {
    pub rules: Vec<Rule>,
    #[serde(flatten)]
    #[validate(nested)]
    pub caps: Caps,
}

async fn banner_rules(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<BannerRules>, Error> {
    actor.manager()?;
    let row = actor.banner(&app.db, id).await?.row;
    Ok(Json(BannerRules {
        rules: row.rules.0,
        caps: Caps {
            total_cap: row.total_cap,
            session_cap: row.session_cap,
            block_seconds: row.block_seconds,
        },
    }))
}

async fn save_rules(
    db: &impl ConnectionTrait,
    actor: &Actor,
    banner_id: i64,
    rules: Vec<Rule>,
    caps: Option<Caps>,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let before = actor.banner(db, banner_id).await?;
    let mut row = before.row.clone().into_active_model();
    if before.rules.0 != rules {
        row.rules = Set(Rules(rules));
        row.rules_changed_at = Set(Some(now));
    }
    if let Some(caps) = caps {
        set_caps!(row, caps);
    }
    row.updated_at = Set(now);
    let row = row.update(db).await?;
    let subject = banners::subject(&row, before.owner);
    audit::record(db, actor, subject, Some(&before.row), Some(&row)).await?;
    Ok(())
}

async fn update_banner_rules(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<BannerRules>,
) -> Result<StatusCode, Error> {
    let manager_id = actor.manager()?;
    actor.banner(&app.db, id).await?;
    check(&form.rules)?;
    let wanted: HashSet<i64> = references(&form.rules).collect();
    let known = rule_set::Entity::find()
        .filter(rule_set::Column::ManagerId.eq(manager_id))
        .filter(rule_set::Column::Id.is_in(wanted.iter().copied()))
        .all(&app.db)
        .await?;
    if known.len() != wanted.len() {
        return Err(Error::field("rules", "A rule set no longer exists"));
    }
    let db = app.db.begin().await?;
    save_rules(&db, &actor, id, form.rules, Some(form.caps), Utc::now()).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CopyRules {
    /// Banners that get the same rules and caps.
    pub banner_ids: Vec<i64>,
}

async fn copy_banner_rules(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(form): Json<CopyRules>,
) -> Result<StatusCode, Error> {
    actor.manager()?;
    let original = actor.banner(&app.db, id).await?.row;
    let caps = Caps {
        total_cap: original.total_cap,
        session_cap: original.session_cap,
        block_seconds: original.block_seconds,
    };
    let db = app.db.begin().await?;
    for banner_id in form.banner_ids {
        let rules = original.rules.0.clone();
        save_rules(&db, &actor, banner_id, rules, Some(caps), Utc::now()).await?;
    }
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;

    fn rules(json: serde_json::Value) -> Vec<Rule> {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn rules_that_cannot_work_are_refused() {
        let is_ok = |rule: serde_json::Value| check(&rules(serde_json::json!([rule]))).is_ok();
        let pattern = |value: &str| {
            serde_json::json!({
                "logical": "and", "type": "page_url", "op": "matches", "value": value
            })
        };
        assert!(is_ok(pattern("^https://")));
        assert!(!is_ok(pattern("(")));
        let countries = |values: &[&str]| {
            serde_json::json!({
                "logical": "and", "type": "country", "op": "any_of", "values": values
            })
        };
        assert!(is_ok(countries(&["SE"])));
        assert!(!is_ok(countries(&[])), "would never be shown");
        let times = |kind: &str, values: &[u8]| {
            serde_json::json!({
                "logical": "and", "type": kind, "op": "any_of", "values": values,
                "timezone": "Europe/Stockholm",
            })
        };
        for kind in ["day", "hour"] {
            assert!(is_ok(times(kind, &[1])), "{kind}");
            assert!(!is_ok(times(kind, &[])), "{kind}");
        }
    }

    #[tokio::test]
    async fn there_is_a_limit_to_rules() {
        let source = serde_json::json!({
            "logical": "and", "type": "source", "op": "is", "value": "x"
        });
        let many = |count: usize| rules(serde_json::Value::Array(vec![source.clone(); count]));
        assert!(check(&many(MAX_RULES)).is_ok());
        let response = check(&many(MAX_RULES + 1)).unwrap_err().into_response();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(problem["fields"], serde_json::json!({ "rules": "At most 200 rules" }));
    }

    #[test]
    fn a_deleted_set_leaves_the_other_rules() {
        let rule = |ids: &[i64]| serde_json::json!({ "logical": "and", "type": "rule_set", "op": "any_of", "ids": ids });
        let source = serde_json::json!({
            "logical": "or", "type": "source", "op": "is", "value": "x"
        });
        let before = rules(serde_json::json!([rule(&[1]), source.clone(), rule(&[1, 2])]));
        let after = rules(serde_json::json!([source, rule(&[2])]));
        assert_eq!(without_sets(&before, &[1]), Some(after));
        assert_eq!(without_sets(&before, &[3]), None);
    }

    #[test]
    fn a_deleted_set_leaves_the_alternatives_apart() {
        let set = |logical: &str, id: i64| serde_json::json!({ "logical": logical, "type": "rule_set", "op": "any_of", "ids": [id] });
        let source = |logical: &str, value: &str| {
            serde_json::json!({
                "logical": logical, "type": "source", "op": "is", "value": value
            })
        };
        // a and b, or the set and c
        let before = rules(serde_json::json!([
            source("and", "a"),
            source("and", "b"),
            set("or", 1),
            source("and", "c")
        ]));
        let after =
            rules(serde_json::json!([source("and", "a"), source("and", "b"), source("or", "c")]));
        assert_eq!(without_sets(&before, &[1]), Some(after));
        // An alternative that was nothing but the set goes with it.
        let before =
            rules(serde_json::json!([source("and", "a"), set("or", 1), source("or", "c")]));
        let after = rules(serde_json::json!([source("and", "a"), source("or", "c")]));
        assert_eq!(without_sets(&before, &[1]), Some(after));
    }
}
