//! Checks the migrations against a real Postgres, and the entities against the migrated schema.

use reoxide_entity as entity;
use reoxide_migration::{Migrator, MigratorTrait};
use sea_orm_migration::sea_orm::{
    ColumnTrait, ConnectionTrait, Database, DatabaseConnection, DbBackend, EntityTrait,
    QueryFilter, QueryOrder, Statement, TransactionTrait,
};
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt, runners::AsyncRunner};

async fn database() -> (ContainerAsync<Postgres>, DatabaseConnection) {
    let container = Postgres::default().with_tag("18-alpine").start().await.unwrap();
    let port = container.get_host_port_ipv4(5432).await.unwrap();
    let url = format!("postgres://postgres:postgres@127.0.0.1:{port}/postgres");
    (container, Database::connect(url).await.unwrap())
}

#[tokio::test]
async fn entities_match_the_schema_and_migrations_can_be_undone() {
    let (_container, db) = database().await;
    Migrator::up(&db, None).await.unwrap();

    macro_rules! readable {
        ($($module:ident),+ $(,)?) => {
            $(
                let rows = entity::$module::Entity::find().all(&db).await;
                assert!(rows.is_ok(), "{}: {:?}", stringify!($module), rows.err());
            )+
        };
    }
    readable!(
        account,
        account_preference,
        account_user,
        ad_stat,
        advertiser,
        audit_log,
        authenticator_app,
        banner,
        banner_zone,
        campaign,
        campaign_tracker,
        campaign_zone,
        conversion,
        conversion_value,
        event_log,
        maintenance_run,
        manager,
        passkey,
        priority_history,
        recovery_code,
        rule_set,
        setting,
        stat_batch,
        tracker,
        tracker_append_code,
        tracker_variable,
        upload,
        user,
        variable_website,
        video_stat,
        website,
        zone,
    );

    Migrator::down(&db, None).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
}

/// Every account, with its manager's email address and the names of its users.
async fn accounts(db: &DatabaseConnection) -> Vec<(String, Option<String>, Vec<String>)> {
    let mut found = Vec::new();
    for account in entity::account::Entity::find().order_by_id_asc().all(db).await.unwrap() {
        let manager = entity::manager::Entity::find()
            .filter(entity::manager::Column::AccountId.eq(account.id))
            .one(db)
            .await
            .unwrap();
        let users = entity::account_user::Entity::find()
            .filter(entity::account_user::Column::AccountId.eq(account.id))
            .order_by_asc(entity::account_user::Column::UserId)
            .find_also_related(entity::user::Entity)
            .all(db)
            .await
            .unwrap();
        let names = users.into_iter().filter_map(|(_, user)| Some(user?.username)).collect();
        found.push((account.name, manager.map(|manager| manager.email), names));
    }
    found
}

async fn starts(db: &DatabaseConnection) -> Vec<(String, Option<i64>)> {
    let users = entity::user::Entity::find().order_by_id_asc().all(db).await.unwrap();
    users.into_iter().map(|user| (user.username, user.default_account_id)).collect()
}

/// As they were created before there was a second version of the schema.
const ADMINISTRATORS: &str = "
    INSERT INTO accounts (kind, name) VALUES ('admin', 'Administrator account');
    INSERT INTO users (username, name, email, default_account_id)
        VALUES ('root', 'Root', 'root@example.com', 1), ('second', 'Second', '2@example.com', 1);
    INSERT INTO account_users (account_id, user_id) VALUES (1, 1), (1, 2);";

#[tokio::test]
async fn administrators_without_a_manager_get_one() {
    let (_container, db) = database().await;
    Migrator::up(&db, Some(1)).await.unwrap();
    db.execute_unprepared(ADMINISTRATORS).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    let both = vec!["root".to_owned(), "second".to_owned()];
    let expected = vec![
        ("Administrator account".to_owned(), None, both.clone()),
        ("Default manager".to_owned(), Some("root@example.com".to_owned()), both),
    ];
    assert_eq!(accounts(&db).await, expected);
    assert_eq!(starts(&db).await, [("root".into(), Some(2)), ("second".into(), Some(2))]);
    let users = entity::user::Entity::find().all(&db).await.unwrap();
    assert_ne!(users[0].handle, users[1].handle, "authenticators tell them apart");
}

#[tokio::test]
async fn installations_with_a_manager_stay_as_they_are() {
    let (_container, db) = database().await;
    Migrator::up(&db, Some(1)).await.unwrap();
    db.execute_unprepared(ADMINISTRATORS).await.unwrap();
    let manager = "INSERT INTO accounts (kind, name) VALUES ('manager', 'North');
        INSERT INTO managers (account_id, name, status) VALUES (2, 'North', 'paused');";
    db.execute_unprepared(manager).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    let both = vec!["root".to_owned(), "second".to_owned()];
    let expected = vec![
        ("Administrator account".to_owned(), None, both),
        ("North".to_owned(), Some(String::new()), Vec::new()),
    ];
    assert_eq!(accounts(&db).await, expected);
    assert_eq!(starts(&db).await, [("root".into(), Some(1)), ("second".into(), Some(1))]);
}

#[tokio::test]
async fn a_new_installation_has_no_manager_before_its_administrator() {
    let (_container, db) = database().await;
    Migrator::up(&db, None).await.unwrap();
    assert!(accounts(&db).await.is_empty());
}

#[tokio::test]
async fn maintenance_closes_open_priorities_without_reading_the_others() {
    let (_container, db) = database().await;
    Migrator::up(&db, None).await.unwrap();
    let db = db.begin().await.unwrap();
    // Neither has a query builder. Without the setting, a table this small is always read whole.
    db.execute_unprepared("SET LOCAL enable_seqscan = off").await.unwrap();
    let explain = "EXPLAIN UPDATE priority_history SET expired_at = now() WHERE expired_at IS NULL";
    let plan = db.query_all_raw(Statement::from_string(DbBackend::Postgres, explain)).await;
    let plan: Vec<String> =
        plan.unwrap().iter().map(|row| row.try_get("", "QUERY PLAN").unwrap()).collect();
    let plan = plan.join("\n");
    assert!(plan.contains("on ix_priority_history_open"), "{plan}");
}
