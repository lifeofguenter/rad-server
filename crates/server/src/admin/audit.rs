//! Who has changed what.

use reoxide_entity::audit_log;
use reoxide_entity::enums::AuditAction;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DbErr};
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::access::{Actor, Owner};

/// The thing that was changed.
#[derive(Debug, Clone, Copy)]
pub struct Subject {
    pub context: &'static str,
    pub id: i64,
    pub parent_id: Option<i64>,
    pub owner: Owner,
}

/// Changes by themselves with every update.
const NOISE: [&str; 2] = ["updated_at", "id"];

fn fields(row: &impl Serialize) -> Map<String, Value> {
    serde_json::to_value(row).and_then(serde_json::from_value).expect("rows are structs")
}

/// Records a change from `before` to `after`. Without `before` something was created, and without
/// `after` it was deleted. Updates that change nothing are not recorded.
pub async fn record<M: Serialize>(
    db: &impl ConnectionTrait,
    actor: &Actor,
    subject: Subject,
    before: Option<&M>,
    after: Option<&M>,
) -> Result<(), DbErr> {
    let (action, mut details) = match (before, after) {
        (None, Some(row)) => (AuditAction::Create, fields(row)),
        (Some(row), None) => (AuditAction::Delete, fields(row)),
        // Without either, nothing has changed either.
        (before, after) => {
            let (before, after) = (before.map(fields), after.map(fields));
            let (before, after) = (before.unwrap_or_default(), after.unwrap_or_default());
            let changed = after.into_iter().filter_map(|(name, to)| {
                let from = before.get(&name).cloned().unwrap_or_default();
                (from != to).then(|| (name, json!({ "from": from, "to": to })))
            });
            (AuditAction::Update, changed.collect())
        }
    };
    details.retain(|name, _| !NOISE.contains(&name.as_str()));
    if action == AuditAction::Update && details.is_empty() {
        return Ok(());
    }
    // Keeps the log readable after a rename or a deletion.
    let name = after.or(before).and_then(|row| fields(row).remove("name"));
    let entry = audit_log::ActiveModel {
        user_id: Set(Some(actor.user.id)),
        username: Set(actor.user.username.clone()),
        account_id: Set(subject.owner.manager_account),
        advertiser_account_id: Set(subject.owner.advertiser_account),
        website_account_id: Set(subject.owner.website_account),
        action: Set(action),
        context: Set(subject.context.to_owned()),
        context_id: Set(subject.id),
        parent_id: Set(subject.parent_id),
        details: Set(json!({ "name": name, "fields": details })),
        ..Default::default()
    };
    entry.insert(db).await?;
    Ok(())
}
