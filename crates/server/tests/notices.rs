//! Emails that people get about their campaigns.

mod common;

use chrono::{DateTime, Utc};
use common::{Agency, World, run};
use reoxide_entity::enums::*;
use reoxide_entity::{
    account_preference, account_user, ad_stat, advertiser, banner, campaign, event_log,
    maintenance_run, manager, user,
};
use reoxide_server::app::App;
use reoxide_server::mail::Mailer;
use reoxide_server::maintenance;
use reoxide_server::maintenance::notices::Notifier;
use reoxide_server::settings::Settings;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel,
    QueryFilter, QueryOrder,
};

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
fn a_sender_that_comes_with_the_server_sends_everything_and_replies_reach_the_manager() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        let mut manager: manager::ActiveModel = agency.manager.clone().into();
        manager.email = Set("manager@agency.example".into());
        manager.contact = Set("Kim".into());
        manager.update(&world.db).await.unwrap();
        change_advertiser(&world, &agency, |row| row.report_status_changes = Set(true)).await;
        let campaign = world.campaign(&agency, 0).await;
        change_campaign(&world, &campaign, |row| row.target_impressions = Set(Some(1500))).await;
        let banner = world.html_banner(&campaign, "ad").await;
        impressions(&world, "16T08:00:00", banner.id, 1500).await;

        let sender = "Ad Server <noreply@server.example>".parse().unwrap();
        let mailer = Mailer::stub("https://admin.example").with_sender(Some(sender));
        maintenance::run(&world.db, &mailer, at("16T10:00:05")).await.unwrap();
        let sent = mailer.sent().await;
        assert_eq!(recipients(&sent), ["alex@shop.example"]);
        let stopped = &sent[0].1;
        assert!(stopped.contains("From: \"Ad Server\" <noreply@server.example>"), "{stopped}");
        assert!(stopped.contains("Reply-To: Kim <manager@agency.example>"), "{stopped}");

        // Without the manager's details it is all the server's.
        let mut settings = Settings::load(&world.db).await.unwrap();
        settings.email.use_manager_details = false;
        let config = mailer.fixed(&settings.email);
        assert_eq!(
            (config.from_name.as_str(), config.from_address.as_str()),
            ("Ad Server", "noreply@server.example")
        );
        settings.save(&world.db).await.unwrap();
        let other = world.campaign(&agency, 0).await;
        change_campaign(&world, &other, |row| row.target_impressions = Set(Some(1500))).await;
        let banner = world.html_banner(&other, "ad").await;
        impressions(&world, "16T10:00:00", banner.id, 1500).await;
        maintenance::run(&world.db, &mailer, at("16T11:00:05")).await.unwrap();
        let sent = mailer.sent().await;
        let stopped = &sent.last().unwrap().1;
        assert!(stopped.contains("From: \"Ad Server\" <noreply@server.example>"), "{stopped}");
        assert!(!stopped.contains("Reply-To:"), "{stopped}");
        assert!(stopped.contains("Regards,\r\n   Ad Server"), "{stopped}");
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

/// The line under the head of a campaign.
const RULE: &str = "=======================================================";

/// The plain text of an email, decoded from what the mail server gets.
fn plain(message: &str) -> String {
    let (_, part) = message.split_once("Content-Type: text/plain; charset=utf-8\r\n").unwrap();
    let (headers, body) = part.split_once("\r\n\r\n").unwrap();
    let body = body.split("\r\n--").next().unwrap();
    let body = if headers.contains("quoted-printable") {
        let mut bytes = body.replace("=\r\n", "").into_bytes().into_iter();
        let mut decoded = Vec::new();
        while let Some(byte) = bytes.next() {
            if byte != b'=' {
                decoded.push(byte);
                continue;
            }
            let hex = [bytes.next().unwrap(), bytes.next().unwrap()];
            decoded.push(u8::from_str_radix(std::str::from_utf8(&hex).unwrap(), 16).unwrap());
        }
        String::from_utf8(decoded).unwrap()
    } else {
        body.to_owned()
    };
    body.replace("\r\n", "\n")
}

#[test]
fn advertisers_hear_when_a_campaign_starts() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        // Without a contact the name of the manager is used.
        let mut manager: manager::ActiveModel = agency.manager.clone().into();
        manager.email = Set("manager@agency.example".into());
        manager.update(&world.db).await.unwrap();
        change_advertiser(&world, &agency, |row| {
            row.contact = Set("Alex".into());
            row.report_status_changes = Set(true);
            row.report = Set(true);
        })
        .await;
        let campaign = world.campaign(&agency, 0).await;
        change_campaign(&world, &campaign, |row| {
            row.status = Set(CampaignStatus::Awaiting);
            row.starts_at = Set(Some(at("16T10:00:00")));
        })
        .await;
        let banner = world.html_banner(&campaign, "ad").await;
        let mut unlinked = banner.clone().into_active_model();
        unlinked.click_url = Set(String::new());
        unlinked.update(&world.db).await.unwrap();

        let mailer = Mailer::stub("https://admin.example");
        maintenance::run(&world.db, &mailer, at("16T10:00:05")).await.unwrap();
        let sent = mailer.sent().await;
        assert_eq!(recipients(&sent), ["alex@shop.example"], "no report without statistics");
        let started = &sent[0].1;
        assert!(started.contains("Subject: Campaign activated: Advertiser"), "{started}");
        assert!(started.contains("From: Manager <manager@agency.example>"), "{started}");
        let text = format!(
            "Dear Alex,\n\nYour campaign shown below has been activated because\nthe campaign \
             activation date has been reached.\n\nCampaign [id{campaign}] Campaign\n\
             https://admin.example/statistics/campaigns/{campaign}\n{RULE}\n\n Banner  \
             [id{banner}] Banner\n\n\nRegards,\n   Manager",
            campaign = campaign.id,
            banner = banner.id,
        );
        assert_eq!(plain(started), text);
        let log = event_log::Entity::find().all(&world.db).await.unwrap();
        let kinds: Vec<_> = log.iter().map(|row| row.kind.as_str()).collect();
        assert_eq!(kinds, ["campaign_started", "status_mailed"]);
    });
}

async fn add_stat(world: &World, banner_id: i64, counts: (i64, i64, i64, i64)) {
    let (requests, impressions, clicks, conversions) = counts;
    let row = ad_stat::ActiveModel {
        interval_start: Set(at("16T08:00:00")),
        campaign_id: Set(world.campaign_of(banner_id).await),
        banner_id: Set(banner_id),
        zone_id: Set(1),
        requests: Set(requests),
        impressions: Set(impressions),
        clicks: Set(clicks),
        conversions: Set(conversions),
        ..Default::default()
    };
    ad_stat::Entity::insert(row).exec_without_returning(&world.db).await.unwrap();
}

#[test]
fn a_campaign_that_reaches_its_click_and_sales_targets_says_so() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        change_advertiser(&world, &agency, |row| {
            row.contact = Set("Alex".into());
            row.report_status_changes = Set(true);
            row.report = Set(true);
        })
        .await;
        let campaign = world.campaign(&agency, 0).await;
        change_campaign(&world, &campaign, |row| {
            row.target_clicks = Set(Some(3));
            row.target_conversions = Set(Some(1));
        })
        .await;
        let shown = world.html_banner(&campaign, "ad").await;
        let gone = world.html_banner(&campaign, "ad").await;
        let idle = world.html_banner(&campaign, "ad").await;
        add_stat(&world, shown.id, (100, 100, 3, 1)).await;
        add_stat(&world, gone.id, (50, 50, 0, 0)).await;
        add_stat(&world, idle.id, (7, 0, 0, 0)).await;
        // Its statistics stay.
        banner::Entity::delete_by_id(gone.id).exec(&world.db).await.unwrap();

        let mailer = Mailer::stub("https://admin.example");
        maintenance::run(&world.db, &mailer, at("16T10:00:05")).await.unwrap();
        let sent = mailer.sent().await;
        assert_eq!(recipients(&sent), ["alex@shop.example", "alex@shop.example"]);
        let stopped = plain(&sent[0].1);
        let text = format!(
            "Dear Alex,\n\nYour campaign shown below has been deactivated because:\n  - there are \
             no Clicks remaining\n  - there are no Sales remaining.\n\nCampaign [id{campaign}] \
             Campaign\nhttps://admin.example/statistics/campaigns/{campaign}\n{RULE}\n\n Banner  \
             [id{shown}] Banner\n  linked to: https://shop.example/landing\n\n Banner  [id{idle}] \
             Banner\n  linked to: https://shop.example/landing\n\n\nRegards,\n   Manager",
            campaign = campaign.id,
            shown = shown.id,
            idle = idle.id,
        );
        assert_eq!(stopped, text);

        let report = plain(&sent[1].1);
        assert!(sent[1].1.contains("Subject: Advertiser report: Advertiser"), "{report}");
        let deleted = format!(" Banner  [id{}] Deleted banner\n ---", gone.id);
        assert!(report.contains(&deleted), "{report}");
        assert!(report.contains("\n  Conversions (Total):               1\n"), "{report}");
        assert!(!report.contains(&format!("[id{}]", idle.id)), "nothing to tell: {report}");
    });
}

async fn add_person(world: &World, account_id: i64, name: &str, email: &str) {
    let row = user::ActiveModel {
        username: Set(name.to_lowercase()),
        name: Set(name.into()),
        email: Set(email.into()),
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

#[test]
fn each_address_gets_a_warning_once_and_only_what_it_asked_for() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        change_advertiser(&world, &agency, |row| row.contact = Set("Alex".into())).await;
        // The same person works for the manager. There is no administrator.
        add_person(&world, agency.manager.account_id, "Alex", "ALEX@shop.example").await;
        let no_counting = account_preference::ActiveModel {
            account_id: Set(agency.advertiser.account_id),
            name: Set("warn_email_advertiser_impression_limit".into()),
            value: Set(0.into()),
        };
        let insert = account_preference::Entity::insert(no_counting);
        insert.exec_without_returning(&world.db).await.unwrap();
        let campaign = world.campaign(&agency, 0).await;
        change_campaign(&world, &campaign, |row| {
            row.target_impressions = Set(Some(1000));
            row.ends_at = Set(Some(at("18T12:30:00")));
        })
        .await;
        let banner = world.html_banner(&campaign, "ad").await;

        let mailer = Mailer::stub("https://admin.example");
        impressions(&world, "16T08:00:00", banner.id, 850).await;
        impressions(&world, "16T10:00:00", banner.id, 20).await;
        impressions(&world, "16T11:00:00", banner.id, 60).await;
        for hour in [10, 11, 12] {
            maintenance::run(&world.db, &mailer, at(&format!("16T{hour}:00:05"))).await.unwrap();
        }
        let sent = mailer.sent().await;
        assert_eq!(recipients(&sent), ["ALEX@shop.example"], "only the manager counts");
        let low = "The campaign belonging to Advertiser shown below has less than 100 impressions";
        assert!(plain(&sent[0].1).contains(low), "{}", sent[0].1);

        for _ in 0..2 {
            maintenance::run(&world.db, &mailer, at("16T13:00:05")).await.unwrap();
        }
        let sent = mailer.sent().await;
        assert_eq!(recipients(&sent[1..]), ["alex@shop.example"], "once for both accounts");
        let ending = "Your campaign shown below is due to end on 2026-12-18.";
        assert!(plain(&sent[1].1).contains(ending), "{}", sent[1].1);
    });
}

#[test]
fn a_campaign_deleted_while_warnings_go_out_gets_none() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        change_advertiser(&world, &agency, |_| {}).await;
        let (ending, deleted) =
            (world.campaign(&agency, 0).await, world.campaign(&agency, 0).await);
        for (campaign, end) in [(&ending, "18T12:30:00"), (&deleted, "18T12:45:00")] {
            change_campaign(&world, campaign, |row| row.ends_at = Set(Some(at(end)))).await;
        }
        // A mail server that takes the first email, and fails it once the other campaign is gone.
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("smtp://{}", server.local_addr().unwrap());
        let mailer = Mailer::new(Some(&url), "https://admin.example").unwrap();
        let settings = Settings::load(&world.db).await.unwrap();
        let notifier = Notifier::new(&world.db, &mailer, &settings).await.unwrap();
        let warning = notifier.warnings(at("16T12:00:00"), at("16T13:00:00"));
        let deleting = async {
            let (first, _) = server.accept().await.unwrap();
            campaign::Entity::delete_by_id(deleted.id).exec(&world.db).await.unwrap();
            drop(first);
            loop {
                drop(server.accept().await.unwrap());
            }
        };
        tokio::select! {
            warned = warning => warned.unwrap(),
            () = deleting => {}
        }
        let failed = event_log::Entity::find().filter(event_log::Column::Kind.eq("mail_failed"));
        let failed = failed.all(&world.db).await.unwrap();
        let about: Vec<_> = failed.iter().map(|row| row.object_id).collect();
        assert_eq!(about, [Some(ending.id)]);
    });
}

#[test]
fn status_emails_are_only_about_campaigns_that_are_still_there_and_wanted() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        change_advertiser(&world, &agency, |row| row.report_status_changes = Set(true)).await;
        let deleted = world.campaign(&agency, 0).await;
        change_campaign(&world, &deleted, |row| row.ends_at = Set(Some(at("16T09:00:00")))).await;
        // Another advertiser of the manager does not want to hear about it.
        let quiet = advertiser::ActiveModel {
            manager_id: Set(agency.manager.id),
            account_id: Set(world.account(AccountKind::Advertiser, "Quiet").await),
            name: Set("Quiet".into()),
            email: Set("quiet@shop.example".into()),
            ..Default::default()
        };
        let quiet = quiet.insert(&world.db).await.unwrap();
        let unwanted = campaign::ActiveModel {
            advertiser_id: Set(quiet.id),
            name: Set("Unwanted".into()),
            status: Set(CampaignStatus::Running),
            priority: Set(0),
            ends_at: Set(Some(at("16T09:00:00"))),
            ..Default::default()
        };
        let unwanted = unwanted.insert(&world.db).await.unwrap();

        let options = world.options("http://admin.example").await;
        let (app, _) = App::start(options).await.unwrap();
        let news = maintenance::run_if_due(&app, at("16T10:00:05")).await.unwrap().unwrap();
        // Before the emails are written.
        campaign::Entity::delete_by_id(deleted.id).exec(&world.db).await.unwrap();
        let mailer = Mailer::stub("https://admin.example");
        news.send(&world.db, &mailer).await.unwrap();
        assert_eq!(recipients(&mailer.sent().await), [""; 0]);
        let row = campaign::Entity::find_by_id(unwanted.id).one(&world.db).await.unwrap();
        assert_eq!(row.unwrap().status, CampaignStatus::Expired);
    });
}

#[test]
fn an_email_that_cannot_be_sent_is_logged_and_the_report_tried_again() {
    run(async |world| {
        configure(&world).await;
        let agency = world.agency().await;
        let mut manager: manager::ActiveModel = agency.manager.clone().into();
        manager.email = Set("kim at agency.example".into());
        manager.update(&world.db).await.unwrap();
        change_advertiser(&world, &agency, |row| {
            row.contact = Set("Alex".into());
            row.report = Set(true);
            row.report_interval = Set(1);
        })
        .await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "ad").await;
        impressions(&world, "16T08:00:00", banner.id, 10).await;

        let mailer = Mailer::stub("https://admin.example");
        for time in ["17T00:00:05", "18T00:00:05"] {
            maintenance::run(&world.db, &mailer, at(time)).await.unwrap();
        }
        assert!(mailer.sent().await.is_empty());
        let log = event_log::Entity::find().order_by_asc(event_log::Column::Id);
        let log = log.all(&world.db).await.unwrap();
        let found: Vec<_> = log
            .iter()
            .map(|row| (row.kind.as_str(), row.object_id, row.details.as_str()))
            .collect();
        let details =
            "Advertiser report: Advertiser\nAlex <alex@shop.example>\n\nMissing domain or user";
        let failed = ("mail_failed", Some(agency.advertiser.id), details);
        assert_eq!(found, [failed, failed]);
        let row = advertiser::Entity::find_by_id(agency.advertiser.id).one(&world.db).await;
        assert_eq!(row.unwrap().unwrap().report_last_date, None, "tried again the next day");
    });
}

#[test]
fn people_without_names_are_greeted_as_sir_or_madam() {
    run(async |world| {
        // Neither a name nor a company to sign with.
        let mut settings = Settings::load(&world.db).await.unwrap();
        settings.email.from_address = "ads@server.example".into();
        settings.email.use_manager_details = false;
        settings.save(&world.db).await.unwrap();
        let agency = world.agency().await;
        change_advertiser(&world, &agency, |row| {
            row.name = Set("\n".into());
            row.contact = Set(String::new());
            row.email = Set(String::new());
            row.report_status_changes = Set(true);
        })
        .await;
        add_person(&world, agency.advertiser.account_id, "", "robin@shop.example").await;
        let campaign = world.campaign(&agency, 0).await;
        change_campaign(&world, &campaign, |row| {
            row.status = Set(CampaignStatus::Awaiting);
            row.starts_at = Set(Some(at("16T10:00:00")));
        })
        .await;
        let banner = world.html_banner(&campaign, "ad").await;

        let mailer = Mailer::stub("https://admin.example");
        maintenance::run(&world.db, &mailer, at("16T10:00:05")).await.unwrap();
        let sent = mailer.sent().await;
        assert_eq!(recipients(&sent), ["robin@shop.example"], "nobody without an address");
        let text = format!(
            "Dear Sir/Madam,\n\nYour campaign shown below has been activated because\nthe \
             campaign activation date has been reached.\n\nCampaign [id{campaign}] Campaign\n\
             https://admin.example/statistics/campaigns/{campaign}\n{RULE}\n\n Banner  \
             [id{banner}] Banner\n  linked to: https://shop.example/landing\n\n\n",
            campaign = campaign.id,
            banner = banner.id,
        );
        assert_eq!(plain(&sent[0].1), text);
    });
}
