//! The work between operation intervals: it decides what is billed, and what is shown next.

mod common;

use chrono::{DateTime, Duration, Utc};
use common::{Agency, World, run};
use reoxide_entity::enums::*;
use reoxide_entity::{
    account_preference, ad_stat, banner, banner_zone, campaign, conversion, conversion_value,
    event_log, maintenance_run, priority_history, rule_set, tracker, tracker_variable, zone,
};
use reoxide_server::counter::{Event, Key};
use reoxide_server::mail::Mailer;
use reoxide_server::maintenance;
use reoxide_server::settings::Settings;
use rust_decimal::Decimal;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel, PaginatorTrait, QueryOrder,
};
use serde_json::json;
use uuid::Uuid;

fn at(time: &str) -> DateTime<Utc> {
    format!("2026-12-16T{time}Z").parse().unwrap()
}

async fn stat(world: &World, start: DateTime<Utc>, ids: (i64, i64), counts: (i64, i64)) {
    let row = ad_stat::ActiveModel {
        interval_start: Set(start),
        campaign_id: Set(world.campaign_of(ids.0).await),
        banner_id: Set(ids.0),
        zone_id: Set(ids.1),
        impressions: Set(counts.0),
        clicks: Set(counts.1),
        ..Default::default()
    };
    ad_stat::Entity::insert(row).exec_without_returning(&world.db).await.unwrap();
}

async fn update(
    world: &World,
    campaign: &campaign::Model,
    change: impl FnOnce(&mut campaign::ActiveModel),
) -> campaign::Model {
    let mut row = campaign.clone().into_active_model();
    change(&mut row);
    row.update(&world.db).await.unwrap()
}

async fn status(world: &World, campaign: &campaign::Model) -> CampaignStatus {
    let row = campaign::Entity::find_by_id(campaign.id).one(&world.db).await.unwrap();
    row.unwrap().status
}

async fn revenue(world: &World) -> Vec<(i64, i64, String)> {
    let rows = ad_stat::Entity::find()
        .order_by_asc(ad_stat::Column::IntervalStart)
        .order_by_asc(ad_stat::Column::BannerId)
        .order_by_asc(ad_stat::Column::ZoneId)
        .all(&world.db)
        .await
        .unwrap();
    let revenue =
        |row: ad_stat::Model| (row.banner_id, row.zone_id, row.revenue.normalize().to_string());
    rows.into_iter().map(revenue).collect()
}

#[test]
fn revenue_follows_the_pricing_of_the_campaign() {
    run(async |world| {
        let agency = world.agency().await;
        let mut banners = Vec::new();
        for (kind, rate) in [
            (Some(RevenueType::Cpm), "2.50"),
            (Some(RevenueType::Cpc), "0.35"),
            (Some(RevenueType::Tenancy), "744"),
            (None, "9"),
        ] {
            let campaign = world.campaign(&agency, 0).await;
            let campaign = update(&world, &campaign, |row| {
                row.revenue_type = Set(kind);
                row.revenue = Set(Some(rate.parse().unwrap()));
            });
            banners.push(world.html_banner(&campaign.await, "ad").await.id);
        }
        stat(&world, at("09:00:00"), (banners[0], 1), (1234, 7)).await;
        stat(&world, at("09:00:00"), (banners[1], 1), (1234, 7)).await;
        stat(&world, at("09:00:00"), (banners[2], 1), (10, 0)).await;
        stat(&world, at("09:00:00"), (banners[3], 1), (10, 1)).await;
        // Blank impressions have no campaign.
        stat(&world, at("09:00:00"), (0, 1), (10, 0)).await;
        // Still being counted.
        stat(&world, at("10:00:00"), (banners[0], 1), (1000, 0)).await;
        maintenance::run(&world.db, &Mailer::default(), at("10:00:30")).await.unwrap();
        let of = |index: usize, zone: i64, amount: &str| (banners[index], zone, amount.to_owned());
        let expected = vec![
            (0, 1, "0".to_owned()),
            of(0, 1, "3.085"),
            of(1, 1, "2.45"),
            of(2, 1, "1"),
            of(3, 1, "0"),
            of(0, 1, "0"),
        ];
        assert_eq!(revenue(&world).await, expected);
        let open = ad_stat::Entity::find().all(&world.db).await.unwrap();
        assert_eq!(open.iter().filter(|row| !row.priced).count(), 1);

        // A second zone turns up late: the fixed amount is shared, not doubled.
        stat(&world, at("09:00:00"), (banners[2], 2), (5, 0)).await;
        maintenance::run(&world.db, &Mailer::default(), at("10:30:00")).await.unwrap();
        let shared = revenue(&world).await;
        assert!(shared.contains(&of(2, 1, "0.5")) && shared.contains(&of(2, 2, "0.5")));
        assert!(shared.contains(&of(0, 1, "3.085")), "other rows stay as they are");
    });
}

#[test]
fn conversions_are_judged_once_and_the_approved_ones_counted() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let campaign = update(&world, &campaign, |row| {
            row.revenue_type = Set(Some(RevenueType::Cpa));
            row.revenue = Set(Some(Decimal::from(4)));
        });
        let banner = world.html_banner(&campaign.await, "ad").await;
        let tracker = tracker::ActiveModel {
            advertiser_id: Set(agency.advertiser.id),
            name: Set("Sale".into()),
            status: Set(ConversionStatus::Approved),
            kind: Set(TrackerKind::Sale),
            variable_method: Set(VariableMethod::Js),
            ..Default::default()
        };
        let tracker = tracker.insert(&world.db).await.unwrap();
        let variable = async |name: &str, purpose: Option<VariablePurpose>, unique: bool| {
            let row = tracker_variable::ActiveModel {
                tracker_id: Set(tracker.id),
                name: Set(name.into()),
                data_type: Set(VariableType::Numeric),
                purpose: Set(purpose),
                is_unique: Set(unique),
                unique_window: Set(if unique { 3600 } else { 0 }),
                reject_if_empty: Set(unique),
                ..Default::default()
            };
            row.insert(&world.db).await.unwrap().id
        };
        let order = variable("order", None, true).await;
        let value = variable("value", Some(VariablePurpose::BasketValue), false).await;
        let items = variable("items", Some(VariablePurpose::NumItems), false).await;
        let convert = async |time: &str, status: ConversionStatus, values: &[(i64, &str)]| {
            let row = conversion::ActiveModel {
                key: Set(Uuid::now_v7()),
                tracker_id: Set(tracker.id),
                campaign_id: Set(banner.campaign_id),
                banner_id: Set(banner.id),
                zone_id: Set(1),
                converted_at: Set(at(time)),
                action_at: Set(at(time)),
                action: Set(ConversionAction::Click),
                window_seconds: Set(86400),
                status: Set(status),
                ..Default::default()
            };
            let id = row.insert(&world.db).await.unwrap().id;
            for (variable_id, value) in values {
                let row = conversion_value::ActiveModel {
                    conversion_id: Set(id),
                    variable_id: Set(*variable_id),
                    value: Set((*value).into()),
                };
                conversion_value::Entity::insert(row)
                    .exec_without_returning(&world.db)
                    .await
                    .unwrap();
            }
            id
        };
        use ConversionStatus::{Approved, Disapproved, Duplicate, Pending};
        let first = [(order, "A1"), (value, "19.90"), (items, "2")];
        let first = convert("09:05:00", Approved, &first).await;
        convert("09:06:00", Approved, &[(order, "A1"), (value, "19.90")]).await;
        convert("09:07:00", Approved, &[(order, "")]).await;
        convert("09:08:00", Pending, &[(order, "A2"), (value, "5")]).await;
        convert("09:09:00", Approved, &[(order, "A3"), (value, "not a number")]).await;
        // Outside the window of the first two, and not due yet.
        convert("10:06:01", Approved, &[(order, "A1")]).await;

        for _ in 0..2 {
            maintenance::run(&world.db, &Mailer::default(), at("10:10:00")).await.unwrap();
        }
        let rows = conversion::Entity::find().order_by_asc(conversion::Column::Id);
        let rows = rows.all(&world.db).await.unwrap();
        let found: Vec<_> = rows
            .iter()
            .map(|row| (row.status, row.comment.as_str(), row.processed, row.counted))
            .collect();
        let duplicate = format!("Duplicate of conversion ID {first}");
        let expected = [
            (Approved, "", true, true),
            (Duplicate, duplicate.as_str(), true, false),
            (Disapproved, "Rejected because order is empty", true, false),
            (Pending, "", true, false),
            (Approved, "", true, true),
            (Approved, "", false, false),
        ];
        assert_eq!(found, expected);

        let stats = ad_stat::Entity::find().all(&world.db).await.unwrap();
        assert_eq!(stats.len(), 1);
        assert_eq!((stats[0].interval_start, stats[0].conversions), (at("09:00:00"), 2));
        assert_eq!(stats[0].basket_value, "19.90".parse().unwrap());
        assert_eq!((stats[0].items, stats[0].revenue.normalize()), (2, Decimal::from(8)));

        maintenance::run(&world.db, &Mailer::default(), at("11:00:01")).await.unwrap();
        let stats = ad_stat::Entity::find().all(&world.db).await.unwrap();
        assert_eq!(stats.iter().map(|row| row.conversions).sum::<i64>(), 3);
    });
}

#[test]
fn absurd_values_do_not_stop_maintenance() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "ad").await;
        let tracker = tracker::ActiveModel {
            advertiser_id: Set(agency.advertiser.id),
            name: Set("Sale".into()),
            status: Set(ConversionStatus::Approved),
            kind: Set(TrackerKind::Sale),
            variable_method: Set(VariableMethod::Js),
            ..Default::default()
        };
        let tracker = tracker.insert(&world.db).await.unwrap();
        let mut variables = Vec::new();
        for purpose in [
            VariablePurpose::BasketValue,
            VariablePurpose::BasketValue,
            VariablePurpose::NumItems,
            VariablePurpose::NumItems,
        ] {
            let row = tracker_variable::ActiveModel {
                tracker_id: Set(tracker.id),
                name: Set(format!("v{}", variables.len())),
                data_type: Set(VariableType::Numeric),
                purpose: Set(Some(purpose)),
                ..Default::default()
            };
            variables.push(row.insert(&world.db).await.unwrap().id);
        }
        let most = Decimal::MAX.to_string();
        for (time, values) in [
            ("09:05:00", ["99999999999999999", "5", "9000000000000000000", "1"]),
            ("09:06:00", [most.as_str(), most.as_str(), "9000000000000000000", most.as_str()]),
            ("09:07:00", ["20", "0.50", "2", "1"]),
            // In the last minute of the hour. Its values may still be on their way.
            ("09:59:30", ["7", "0", "1", "0"]),
        ] {
            let row = conversion::ActiveModel {
                key: Set(Uuid::now_v7()),
                tracker_id: Set(tracker.id),
                campaign_id: Set(banner.campaign_id),
                banner_id: Set(banner.id),
                zone_id: Set(1),
                converted_at: Set(at(time)),
                action_at: Set(at(time)),
                action: Set(ConversionAction::Click),
                window_seconds: Set(86400),
                status: Set(ConversionStatus::Approved),
                ..Default::default()
            };
            let id = row.insert(&world.db).await.unwrap().id;
            for (variable_id, value) in variables.iter().zip(values) {
                let row = conversion_value::ActiveModel {
                    conversion_id: Set(id),
                    variable_id: Set(*variable_id),
                    value: Set(value.into()),
                };
                let insert = conversion_value::Entity::insert(row);
                insert.exec_without_returning(&world.db).await.unwrap();
            }
        }
        maintenance::run(&world.db, &Mailer::default(), at("10:00:05")).await.unwrap();
        let sums = async || {
            let rows = ad_stat::Entity::find().all(&world.db).await.unwrap();
            assert_eq!(rows.len(), 1);
            (rows[0].conversions, rows[0].basket_value.normalize().to_string(), rows[0].items)
        };
        assert_eq!(sums().await, (3, "25.5".to_owned(), 4));
        maintenance::run(&world.db, &Mailer::default(), at("11:00:05")).await.unwrap();
        assert_eq!(sums().await, (4, "32.5".to_owned(), 5));
    });
}

#[test]
fn days_without_a_midnight_are_whole_days() {
    run(async |world| {
        let agency = world.agency().await;
        let zone = world.zone(&agency).await;
        let (_, banner) = contract(&world, &agency, 5).await;
        world.link(&banner, &zone).await;
        let timezone = account_preference::ActiveModel {
            account_id: Set(agency.manager.account_id),
            name: Set("timezone".into()),
            value: Set("America/Santiago".into()),
        };
        let insert = account_preference::Entity::insert(timezone);
        insert.exec_without_returning(&world.db).await.unwrap();
        // It is 22:00 there. At midnight, clocks go to 1:00.
        let now: DateTime<Utc> = "2026-09-06T02:00:10Z".parse().unwrap();
        for hour in 1..=168 {
            let start = now - Duration::seconds(10) - Duration::hours(hour);
            stat(&world, start, (0, zone.id), (100, 0)).await;
        }
        maintenance::run(&world.db, &Mailer::default(), now).await.unwrap();
        assert!(link_priority(&world, &banner, &zone).await.0 > 0.0, "two hours are left");
    });
}

#[test]
fn campaigns_start_and_stop_when_they_should() {
    run(async |world| {
        let agency = world.agency().await;
        let make = async |change: fn(&mut campaign::ActiveModel)| {
            let campaign = world.campaign(&agency, 0).await;
            update(&world, &campaign, change).await
        };
        let reached = make(|row| row.target_impressions = Set(Some(100))).await;
        let short = make(|row| row.target_impressions = Set(Some(101))).await;
        let clicks = make(|row| row.target_clicks = Set(Some(3))).await;
        let ended = make(|row| row.ends_at = Set(Some(at("09:59:59")))).await;
        let ending = make(|row| row.ends_at = Set(Some(at("10:59:59")))).await;
        let due = make(|row| {
            row.status = Set(CampaignStatus::Awaiting);
            row.starts_at = Set(Some(at("10:00:00")));
        });
        let due = due.await;
        let early = make(|row| {
            row.status = Set(CampaignStatus::Awaiting);
            row.starts_at = Set(Some(at("11:00:00")));
        });
        let early = early.await;
        let weightless = make(|row| {
            row.status = Set(CampaignStatus::Awaiting);
            row.starts_at = Set(Some(at("10:00:00")));
            row.weight = Set(0);
        });
        let weightless = weightless.await;
        let paused = make(|row| {
            row.status = Set(CampaignStatus::Paused);
            row.ends_at = Set(Some(at("09:00:00")));
        });
        let paused = paused.await;
        for campaign in [&reached, &short, &clicks] {
            let banner = world.html_banner(campaign, "ad").await;
            stat(&world, at("08:00:00"), (banner.id, 1), (60, 1)).await;
            stat(&world, at("09:00:00"), (banner.id, 2), (40, 2)).await;
        }
        maintenance::run(&world.db, &Mailer::default(), at("10:00:10")).await.unwrap();
        use CampaignStatus::{Awaiting, Expired, Paused, Running};
        for (campaign, expected) in [
            (&reached, Expired),
            (&short, Running),
            (&clicks, Expired),
            (&ended, Expired),
            (&ending, Running),
            (&due, Running),
            (&early, Awaiting),
            (&weightless, Awaiting),
            (&paused, Paused),
        ] {
            assert_eq!(status(&world, campaign).await, expected, "campaign {}", campaign.id);
        }
        assert_eq!(event_log::Entity::find().count(&world.db).await.unwrap(), 4);
    });
}

async fn link_priority(world: &World, banner: &banner::Model, zone: &zone::Model) -> (f64, f64) {
    let link = banner_zone::Entity::find_by_id((banner.id, zone.id));
    let link = link.one(&world.db).await.unwrap().unwrap();
    (link.priority, link.priority_factor)
}

/// A contract campaign with 240 impressions per day and one banner in the zone.
async fn contract(world: &World, agency: &Agency, level: i16) -> (campaign::Model, banner::Model) {
    let campaign = world.campaign(agency, level).await;
    let campaign = update(world, &campaign, |row| row.daily_impressions = Set(Some(240))).await;
    let banner = world.html_banner(&campaign, "ad").await;
    (campaign, banner)
}

#[test]
fn contract_ads_get_the_share_they_need() {
    run(async |world| {
        let agency = world.agency().await;
        let zone = world.zone(&agency).await;
        let (campaign, banner) = contract(&world, &agency, 5).await;
        world.link(&banner, &zone).await;
        // Evenly 40 impressions in every hour of the last week.
        for hour in 1..=168 {
            let start = at("00:00:00") - Duration::hours(hour);
            stat(&world, start, (0, zone.id), (40, 0)).await;
        }
        maintenance::run(&world.db, &Mailer::default(), at("00:00:10")).await.unwrap();
        assert_eq!(link_priority(&world, &banner, &zone).await, (0.25, 1.0), "10 of 40 an hour");
        let direct = banner::Entity::find_by_id(banner.id).one(&world.db).await.unwrap().unwrap();
        assert!(direct.direct_priority > 0.0, "also when requested without a zone");
        let history = priority_history::Entity::find().all(&world.db).await.unwrap();
        assert_eq!(history.len(), 2, "one for the zone, one for direct selection");
        assert!(history.iter().all(|row| row.expired_at.is_none()));

        // It got 5 instead of 10, so it is asked for more often than it should be needed.
        stat(&world, at("00:00:00"), (banner.id, zone.id), (5, 0)).await;
        stat(&world, at("00:00:00"), (0, zone.id), (35, 0)).await;
        maintenance::run(&world.db, &Mailer::default(), at("01:00:10")).await.unwrap();
        let (priority, factor) = link_priority(&world, &banner, &zone).await;
        assert!((priority - 0.25).abs() < 0.01, "{priority}");
        assert!((factor - 2.0).abs() < 0.01, "{factor}");
        let current = priority_history::Entity::find().all(&world.db).await.unwrap();
        assert_eq!(current.iter().filter(|row| row.expired_at.is_none()).count(), 2);

        // New delivery rules make the past useless.
        let mut changed = banner.clone().into_active_model();
        changed.rules_changed_at = Set(Some(Utc::now() + Duration::minutes(1)));
        changed.update(&world.db).await.unwrap();
        stat(&world, at("01:00:00"), (banner.id, zone.id), (5, 0)).await;
        stat(&world, at("01:00:00"), (0, zone.id), (35, 0)).await;
        maintenance::run(&world.db, &Mailer::default(), at("02:00:10")).await.unwrap();
        assert_eq!(link_priority(&world, &banner, &zone).await.1, 1.0);

        update(&world, &campaign, |row| row.status = Set(CampaignStatus::Paused)).await;
        maintenance::run(&world.db, &Mailer::default(), at("03:00:10")).await.unwrap();
        assert_eq!(link_priority(&world, &banner, &zone).await, (0.0, 1.0));
        let direct = banner::Entity::find_by_id(banner.id).one(&world.db).await.unwrap().unwrap();
        assert_eq!(direct.direct_priority, 0.0);
    });
}

#[test]
fn higher_levels_are_served_first_when_a_zone_is_oversold() {
    run(async |world| {
        let agency = world.agency().await;
        let zone = world.zone(&agency).await;
        let (_, high) = contract(&world, &agency, 8).await;
        let (_, low) = contract(&world, &agency, 3).await;
        let (_, lowest) = contract(&world, &agency, 1).await;
        for banner in [&high, &low, &lowest] {
            world.link(banner, &zone).await;
        }
        for hour in 1..=168 {
            let start = at("00:00:00") - Duration::hours(hour);
            stat(&world, start, (0, zone.id), (16, 0)).await;
        }
        maintenance::run(&world.db, &Mailer::default(), at("00:00:10")).await.unwrap();
        assert_eq!(link_priority(&world, &high, &zone).await.0, 10.0 / 16.0);
        assert_eq!(link_priority(&world, &low, &zone).await.0, 6.0 / 16.0);
        let rows = banner_zone::Entity::find().all(&world.db).await.unwrap();
        let starved = rows.iter().find(|row| row.banner_id == lowest.id).unwrap();
        assert!(!starved.to_be_delivered);
    });
}

#[test]
fn the_day_of_a_campaign_is_that_of_its_advertiser() {
    run(async |world| {
        let agency = world.agency().await;
        let zone = world.zone(&agency).await;
        let (_, banner) = contract(&world, &agency, 5).await;
        world.link(&banner, &zone).await;
        let timezone = account_preference::ActiveModel {
            account_id: Set(agency.manager.account_id),
            name: Set("timezone".into()),
            value: Set("America/New_York".into()),
        };
        account_preference::Entity::insert(timezone)
            .exec_without_returning(&world.db)
            .await
            .unwrap();
        for hour in 1..=168 {
            let start = at("04:00:00") - Duration::hours(hour);
            stat(&world, start, (0, zone.id), (100, 0)).await;
        }
        // All of today's impressions are done, but at 04:00 UTC it is still yesterday there.
        stat(&world, at("02:00:00"), (banner.id, zone.id), (240, 0)).await;
        maintenance::run(&world.db, &Mailer::default(), at("04:00:10")).await.unwrap();
        assert_eq!(link_priority(&world, &banner, &zone).await.0, 0.0);
        maintenance::run(&world.db, &Mailer::default(), at("05:00:10")).await.unwrap();
        assert!(link_priority(&world, &banner, &zone).await.0 > 0.0);
    });
}

#[test]
fn remnant_campaigns_get_an_ecpm() {
    run(async |world| {
        let agency = world.agency().await;
        let ecpm = async |priority: i16| {
            let campaign = world.campaign(&agency, priority).await;
            let campaign = update(&world, &campaign, |row| {
                row.revenue_type = Set(Some(RevenueType::Cpc));
                row.revenue = Set(Some("0.5".parse().unwrap()));
            });
            let campaign = campaign.await;
            let banner = world.html_banner(&campaign, "ad").await;
            stat(&world, at("08:00:00"), (banner.id, 1), (1000, 20)).await;
            campaign
        };
        let remnant = ecpm(-2).await;
        let contract = ecpm(7).await;
        let lower = ecpm(5).await;
        maintenance::run(&world.db, &Mailer::default(), at("10:00:10")).await.unwrap();
        let value = async |campaign: &campaign::Model| {
            let row = campaign::Entity::find_by_id(campaign.id).one(&world.db).await.unwrap();
            row.unwrap().ecpm
        };
        assert!((value(&remnant).await - 10.0).abs() < 1e-9);
        assert!((value(&contract).await - 10.0).abs() < 1e-9, "whatever the manager prefers");
        assert_eq!(value(&lower).await, 0.0, "only levels 6 to 9 share by eCPM");
    });
}

#[test]
fn several_servers_do_the_work_once_per_interval() {
    run(async |world| {
        let options = world.options("http://127.0.0.1").await;
        let first = reoxide_server::app::App::start(options.clone()).await.unwrap();
        let second = reoxide_server::app::App::start(options).await.unwrap();
        let runs = async || {
            let rows = maintenance_run::Entity::find().all(&world.db).await.unwrap();
            assert!(rows.iter().all(|run| run.error.is_empty() && run.ended_at.is_some()));
            rows.iter().filter(|run| run.kind == MaintenanceKind::Priority).count()
        };
        for expected in [1, 1] {
            let now = at("10:00:05");
            let (a, b) = tokio::join!(
                maintenance::run_if_due(&first.0, now),
                maintenance::run_if_due(&second.0, now),
            );
            a.unwrap();
            b.unwrap();
            assert_eq!(runs().await, expected);
        }
        assert!(maintenance::run_if_due(&second.0, at("11:00:05")).await.unwrap().is_some());
        assert_eq!(runs().await, 2);
        let settings = Settings::load(&world.db).await.unwrap();
        assert_eq!(settings, Settings::default());
    });
}

#[test]
fn requested_priorities_know_the_latest_counts() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "code").await;
        let options = world.options("http://127.0.0.1").await;
        let (app, _) = reoxide_server::app::App::start(options).await.unwrap();
        let view = Key {
            interval_start: at("10:00:00").timestamp(),
            event: Event::Impression,
            ad_id: banner.id,
            zone_id: 0,
        };
        app.counter.count([view]).await;
        app.request_priorities().await;
        assert!(maintenance::priorities_if_requested(&app, at("10:30:00")).await.unwrap());
        assert_eq!(ad_stat::Entity::find().count(&world.db).await.unwrap(), 1);
    });
}

#[test]
fn a_new_price_is_for_what_comes_after_it() {
    run(async |world| {
        let agency = world.agency().await;
        let mut campaigns = Vec::new();
        for (kind, rate) in [
            (Some(RevenueType::Cpm), 4),
            (Some(RevenueType::Cpc), 1),
            (Some(RevenueType::Tenancy), 744),
            (None, 0),
        ] {
            let campaign = world.campaign(&agency, 0).await;
            let campaign = update(&world, &campaign, |row| {
                row.revenue_type = Set(kind);
                row.revenue = Set(Some(Decimal::from(rate)));
            });
            let campaign = campaign.await;
            let banner = world.html_banner(&campaign, "ad").await;
            stat(&world, at("09:00:00"), (banner.id, 1), (1000, 5)).await;
            campaigns.push((campaign, banner));
        }
        maintenance::run(&world.db, &Mailer::default(), at("10:00:10")).await.unwrap();
        let booked = async || -> Vec<String> {
            revenue(&world).await.into_iter().map(|(_, _, revenue)| revenue).collect()
        };
        assert_eq!(booked().await, ["4", "5", "1", "0"]);

        // Twice the price, or another kind of it. Then something is added to the old hour.
        for (index, (campaign, _)) in campaigns.iter().enumerate() {
            update(&world, campaign, |row| {
                row.revenue = Set(Some(Decimal::from(8)));
                if index == 1 || index == 3 {
                    row.revenue_type = Set(Some(RevenueType::Cpm));
                }
            })
            .await;
        }
        for row in ad_stat::Entity::find().all(&world.db).await.unwrap() {
            let clicks = row.clicks;
            let mut row = row.into_active_model();
            row.clicks = Set(clicks + 1);
            row.priced = Set(false);
            row.update(&world.db).await.unwrap();
        }
        stat(&world, at("10:00:00"), (campaigns[0].1.id, 1), (1000, 5)).await;
        maintenance::run(&world.db, &Mailer::default(), at("11:00:10")).await.unwrap();
        assert_eq!(booked().await, ["4", "6", "1", "0", "8"]);
    });
}

#[test]
fn campaigns_that_compete_by_ecpm_start_without_a_weight() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, -2).await;
        let campaign = update(&world, &campaign, |row| {
            row.status = Set(CampaignStatus::Awaiting);
            row.starts_at = Set(Some(at("10:00:00")));
            row.weight = Set(0);
        });
        let campaign = campaign.await;
        maintenance::run(&world.db, &Mailer::default(), at("10:00:10")).await.unwrap();
        assert_eq!(status(&world, &campaign).await, CampaignStatus::Running);
    });
}

#[test]
fn new_rules_in_a_set_make_the_past_useless() {
    run(async |world| {
        let agency = world.agency().await;
        let zone = world.zone(&agency).await;
        let (_, with_set) = contract(&world, &agency, 5).await;
        let (_, without) = contract(&world, &agency, 5).await;
        let set = rule_set::ActiveModel {
            manager_id: Set(agency.manager.id),
            name: Set("Set".into()),
            ..Default::default()
        };
        let set = set.insert(&world.db).await.unwrap();
        let rule =
            json!([{ "logical": "and", "type": "rule_set", "op": "any_of", "ids": [set.id] }]);
        let mut row = with_set.clone().into_active_model();
        row.rules = Set(serde_json::from_value(rule).unwrap());
        row.rules_changed_at = Set(Some(at("00:00:00") - Duration::days(30)));
        row.update(&world.db).await.unwrap();
        for banner in [&with_set, &without] {
            world.link(banner, &zone).await;
        }
        for hour in 1..=168 {
            let start = at("00:00:00") - Duration::hours(hour);
            stat(&world, start, (0, zone.id), (40, 0)).await;
        }
        maintenance::run(&world.db, &Mailer::default(), at("00:00:10")).await.unwrap();
        // Both got half of what was asked for.
        for banner in [&with_set, &without] {
            stat(&world, at("00:00:00"), (banner.id, zone.id), (5, 0)).await;
        }
        stat(&world, at("00:00:00"), (0, zone.id), (30, 0)).await;
        let mut row = set.into_active_model();
        row.rules_changed_at = Set(Some(Utc::now() + Duration::minutes(1)));
        row.update(&world.db).await.unwrap();
        maintenance::run(&world.db, &Mailer::default(), at("01:00:10")).await.unwrap();
        assert_eq!(link_priority(&world, &with_set, &zone).await.1, 1.0);
        assert!(link_priority(&world, &without, &zone).await.1 > 1.5);
    });
}
