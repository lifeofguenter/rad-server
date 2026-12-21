//! What `#[sea_orm::model]` adds to each entity. The server writes through `ActiveModel`, so only
//! these tests call the `ActiveModelEx` methods it generates.

use sea_orm::{DatabaseConnection, DbErr};

macro_rules! write_each {
    ($db:expr, $($entity:ident),* $(,)?) => {$(
        let new: reoxide_entity::$entity::ActiveModelEx =
            reoxide_entity::$entity::ActiveModel::default().into();
        let changed: reoxide_entity::$entity::ActiveModelEx =
            reoxide_entity::$entity::ActiveModel::default().into();
        for error in [new.insert($db).await.err(), changed.update($db).await.err()] {
            assert!(matches!(error, Some(DbErr::Conn(_))), "{}: {error:?}", stringify!($entity));
        }
    )*};
}

#[tokio::test]
async fn every_model_reports_a_database_it_cannot_reach() {
    let db = DatabaseConnection::default();
    write_each!(
        &db,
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
}
