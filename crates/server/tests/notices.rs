//! Emails that people get about their campaigns.

mod common;

use chrono::{DateTime, Utc};
use common::{Agency, World, run};
use reoxide_entity::enums::*;
use reoxide_entity::{
    account_preference, account_user, ad_stat, advertiser, campaign, event_log, maintenance_run,
    manager, user,
};
use reoxide_server::mail::Mailer;
use reoxide_server::maintenance;
use reoxide_server::settings::Settings;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ConnectionTrait, EntityTrait, IntoActiveModel};

fn at(time: &str) -> DateTime<Utc> {
    format!("2026-12-{time}Z").parse().unwrap()
}

async fn impressions(world: &World, start: &str, banner_id: i64, count: i64) {
    let row = ad_stat::ActiveModel {
        interval_start: Set(at(start)),
        campaign_id: Set(world.campaign_of(banner_id).await),
        banner_id: Set(banner_id),
        zone_id: Set(1),
        impressions: Set(count),
        clicks: Set(1),
        ..Default::default()
    };
    ad_stat::Entity::insert(row).exec_without_returning(&world.db).await.unwrap();
}

async fn add_user(world: &World, account_id: i64, name: &str, active: bool) {
    let row = user::ActiveModel {
        username: Set(name.to_lowercase()),
        name: Set(name.into()),
        email: Set(format!("{}@example.com", name.to_lowercase())),
        active: Set(active),
        ..Default::default()
    };
    let user = row.insert(&world.db).await.unwrap();
    let link = account_user::ActiveModel {
        account_id: Set(account_id),
        user_id: Set(user.id),
        ..Default::default()
    };
    account_user::Entity::insert(link).exec_without_returning(&world.db).await.unwrap();
}

async fn configure(world: &World) {
    let mut settings = Settings::load(&world.db).await.unwrap();
    settings.email.from_name = "Ad Operations".into();
    settings.email.from_address = "ads@server.example".into();
    settings.save(&world.db).await.unwrap();
}

async fn change_advertiser(
    world: &World,
    agency: &Agency,
    change: impl FnOnce(&mut advertiser::ActiveModel),
) {
    let mut row = agency.advertiser.clone().into_active_model();
    row.contact = Set("Alex\r\nBcc: victim@example.com".into());
    row.email = Set("alex@shop.example".into());
    change(&mut row);
    row.update(&world.db).await.unwrap();
}

async fn change_campaign(
    world: &World,
    campaign: &campaign::Model,
    change: impl FnOnce(&mut campaign::ActiveModel),
) {
    let mut row = campaign.clone().into_active_model();
    change(&mut row);
    row.update(&world.db).await.unwrap();
}

fn recipients(sent: &[(Vec<String>, String)]) -> Vec<&str> {
    sent.iter().flat_map(|(to, _)| to.iter().map(String::as_str)).collect()
}

#[test]
fn advertisers_hear_when_a_campaign_stops() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        let mut manager: manager::ActiveModel = agency.manager.clone().into();
        manager.email = Set("manager@agency.example".into());
        manager.contact = Set("Kim".into());
        manager.update(&world.db).await.unwrap();
        change_advertiser(&world, &agency, |row| {
            row.report_status_changes = Set(true);
            row.report = Set(true);
        })
        .await;
        add_user(&world, agency.advertiser.account_id, "Robin", true).await;
        add_user(&world, agency.advertiser.account_id, "Gone", false).await;
        let campaign = world.campaign(&agency, 0).await;
        change_campaign(&world, &campaign, |row| row.target_impressions = Set(Some(1500))).await;
        let banner = world.html_banner(&campaign, "ad").await;
        impressions(&world, "16T08:00:00", banner.id, 1500).await;

        let mailer = Mailer::stub("https://admin.example");
        maintenance::run(&world.db, &mailer, at("16T10:00:05")).await.unwrap();
        let sent = mailer.sent().await;
        let expected =
            ["robin@example.com", "alex@shop.example", "robin@example.com", "alex@shop.example"];
        assert_eq!(recipients(&sent), expected, "each gets the news and the final report");
        let stopped = &sent[1].1;
        assert!(stopped.contains("Subject: Campaign deactivated: Advertiser"), "{stopped}");
        assert!(stopped.contains("From: Kim <manager@agency.example>"));
        assert!(!stopped.lines().any(|line| line.starts_with("Bcc:")), "{stopped}");
        assert!(stopped.contains("  - there are no Impressions remaining."));
        let url = format!("https://admin.example/statistics/campaigns/{}", campaign.id);
        assert!(stopped.contains(&url) && stopped.contains("linked to: https://shop.example/"));
        let report = &sent[3].1;
        assert!(report.contains("Subject: Advertiser report: Advertiser"), "{report}");
        assert!(report.contains("Impressions (Total):           1,500"), "{report}");
        assert!(report.contains("2026-12-16:           1,500"));

        maintenance::run(&world.db, &mailer, at("16T11:00:05")).await.unwrap();
        assert_eq!(mailer.sent().await.len(), 4, "nothing new");
        let log = event_log::Entity::find().all(&world.db).await.unwrap();
        assert_eq!(log.iter().filter(|row| row.kind == "status_mailed").count(), 2);
    });
}

#[test]
fn the_news_survives_a_failed_run() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        change_advertiser(&world, &agency, |row| row.report_status_changes = Set(true)).await;
        let campaign = world.campaign(&agency, 0).await;
        change_campaign(&world, &campaign, |row| row.ends_at = Set(Some(at("16T09:30:00")))).await;
        world.html_banner(&campaign, "ad").await;

        let mailer = Mailer::stub("https://admin.example");
        let rename = async |from: &str, to: &str| {
            let sql = format!("ALTER TABLE {from} RENAME TO {to}");
            world.db.execute_unprepared(&sql).await.unwrap();
        };
        // The campaign is stopped, but then no priorities can be stored.
        rename("priority_history", "away").await;
        maintenance::run(&world.db, &mailer, at("16T10:00:05")).await.unwrap_err();
        rename("away", "priority_history").await;
        for time in ["16T10:00:10", "16T11:00:05"] {
            maintenance::run(&world.db, &mailer, at(time)).await.unwrap();
        }
        let sent = mailer.sent().await;
        let news: Vec<_> =
            sent.iter().filter(|(_, text)| text.contains("Campaign deactivated")).collect();
        assert_eq!(news.len(), 1);
        assert!(news[0].1.contains("  - the expiration date has been reached."), "{news:?}");
    });
}

#[test]
fn a_slow_mail_server_does_not_hold_up_priorities() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        change_advertiser(&world, &agency, |row| row.report_status_changes = Set(true)).await;
        let campaign = world.campaign(&agency, 0).await;
        change_campaign(&world, &campaign, |row| row.target_impressions = Set(Some(1500))).await;
        let banner = world.html_banner(&campaign, "ad").await;
        impressions(&world, "16T08:00:00", banner.id, 1500).await;

        // Accepts connections and then says nothing.
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("smtp://{}", server.local_addr().unwrap());
        let mailer = Mailer::new(Some(&url), "https://admin.example").unwrap();
        let work = maintenance::run(&world.db, &mailer, at("16T10:00:05"));
        let connected = tokio::select! {
            _ = work => false,
            connection = server.accept() => connection.is_ok(),
        };
        assert!(connected, "an email was to be sent");
        let runs = maintenance_run::Entity::find().all(&world.db).await.unwrap();
        let done = runs.iter().find(|run| run.kind == MaintenanceKind::Priority);
        assert!(done.is_some_and(|run| run.ended_at.is_some()), "{runs:?}");
    });
}

#[test]
fn warnings_are_sent_once_to_those_who_want_them() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        change_advertiser(&world, &agency, |_| {}).await;
        add_user(&world, admin, "Admin", true).await;
        add_user(&world, agency.manager.account_id, "Manager", true).await;
        let off = account_preference::ActiveModel {
            account_id: Set(agency.manager.account_id),
            name: Set("warn_email_manager".into()),
            value: Set(false.into()),
        };
        account_preference::Entity::insert(off).exec_without_returning(&world.db).await.unwrap();

        let campaign = world.campaign(&agency, 0).await;
        change_campaign(&world, &campaign, |row| row.target_impressions = Set(Some(1000))).await;
        let banner = world.html_banner(&campaign, "ad").await;
        let ending = world.campaign(&agency, 0).await;
        change_campaign(&world, &ending, |row| row.ends_at = Set(Some(at("18T12:30:00")))).await;

        let mailer = Mailer::stub("https://admin.example");
        impressions(&world, "16T08:00:00", banner.id, 850).await;
        maintenance::run(&world.db, &mailer, at("16T10:00:05")).await.unwrap();
        assert_eq!(recipients(&mailer.sent().await), [""; 0]);
        // More than the limit of 100 is left in the last complete hour, but not in this one.
        impressions(&world, "16T10:00:00", banner.id, 20).await;
        impressions(&world, "16T11:00:00", banner.id, 60).await;
        maintenance::run(&world.db, &mailer, at("16T11:00:05")).await.unwrap();
        assert_eq!(recipients(&mailer.sent().await), [""; 0]);
        maintenance::run(&world.db, &mailer, at("16T12:00:05")).await.unwrap();
        let sent = mailer.sent().await;
        assert_eq!(recipients(&sent), ["alex@shop.example", "admin@example.com"]);
        assert!(sent[0].1.contains("Your campaign shown below has less than 100 impressions"));
        assert!(sent[1].1.contains("The campaign belonging to Advertiser shown below"));
        assert!(sent[1].1.contains("Regards,\r\n   Ad Operations"), "{}", sent[1].1);

        // One day ahead, counted like Revive does: two days before the end.
        maintenance::run(&world.db, &mailer, at("16T13:00:05")).await.unwrap();
        let sent = mailer.sent().await;
        assert_eq!(recipients(&sent[2..]), ["alex@shop.example", "admin@example.com"]);
        assert!(sent[2].1.contains("is due to end on 2026-12-18."));
        for hour in 14..20 {
            let now = at(&format!("16T{hour}:00:05"));
            maintenance::run(&world.db, &mailer, now).await.unwrap();
        }
        assert_eq!(mailer.sent().await.len(), 4);
    });
}

#[test]
fn reports_are_sent_every_few_days() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        change_advertiser(&world, &agency, |row| {
            row.report = Set(true);
            row.report_interval = Set(2);
        })
        .await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "ad").await;
        impressions(&world, "15T08:00:00", banner.id, 10).await;
        impressions(&world, "16T08:00:00", banner.id, 20).await;
        impressions(&world, "18T08:00:00", banner.id, 40).await;
        let mailer = Mailer::stub("https://admin.example");
        let mut counts = Vec::new();
        for time in ["17T00:00:05", "17T01:00:05", "18T00:00:05", "19T00:00:05", "21T00:00:05"] {
            maintenance::run(&world.db, &mailer, at(time)).await.unwrap();
            counts.push(mailer.sent().await.len());
        }
        assert_eq!(counts, [1, 1, 1, 2, 2], "no report without anything to say");
        let sent = mailer.sent().await;
        assert!(sent[0].1.contains("all statistics up to 2026-12-16."), "{}", sent[0].1);
        assert!(sent[0].1.contains("Total this period:              30"));
        assert!(sent[1].1.contains("from 2026-12-17 up to 2026-12-18."));
        assert!(sent[1].1.contains("Total this period:              40"));
        assert!(sent[1].1.contains("Impressions (Total):              70"));
    });
}

#[test]
fn nothing_is_sent_without_a_mail_server_or_if_turned_off() {
    run(async |world| {
        let agency = world.agency().await;
        change_advertiser(&world, &agency, |row| row.report_status_changes = Set(true)).await;
        let campaign = world.campaign(&agency, 0).await;
        change_campaign(&world, &campaign, |row| row.ends_at = Set(Some(at("16T09:00:00")))).await;
        let mut settings = Settings::load(&world.db).await.unwrap();
        settings.email.enabled = false;
        settings.save(&world.db).await.unwrap();
        let mailer = Mailer::stub("https://admin.example");
        maintenance::run(&world.db, &mailer, at("16T10:00:05")).await.unwrap();
        assert!(mailer.sent().await.is_empty());
        let row = campaign::Entity::find_by_id(campaign.id).one(&world.db).await.unwrap();
        assert_eq!(row.unwrap().status, CampaignStatus::Expired);
    });
}
