//! Events must reach the statistics exactly once, whatever fails on the way.

mod common;

use chrono::{DateTime, Utc};
use common::{World, run};
use redis::AsyncCommands;
use reoxide_entity::enums::{
    ConversionAction, ConversionStatus, TrackerKind, VariableMethod, VariableType,
};
use reoxide_entity::{
    ad_stat, banner, conversion, conversion_value, stat_batch, tracker, tracker_variable,
    video_stat,
};
use reoxide_server::counter::{self, Conversion, Counter, Event, Key, Tracked, Values};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel, PaginatorTrait};
use testcontainers_modules::redis::Redis;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};
use uuid::Uuid;

const INTERVAL: i64 = 1_800_000_000;

fn key(event: Event, ad_id: i64) -> Key {
    Key { interval_start: INTERVAL, event, ad_id, zone_id: 9 }
}

async fn stats(world: &World) -> Vec<(i64, i64, i64, i64)> {
    let mut rows: Vec<_> = ad_stat::Entity::find()
        .all(&world.db)
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.banner_id, row.requests, row.impressions, row.clicks))
        .collect();
    rows.sort_unstable();
    rows
}

#[test]
fn events_are_added_up_in_postgres() {
    run(async |world| {
        let (counter, task) = Counter::start(world.redis.clone(), world.db.clone());
        let mut redis = world.redis.clone();
        for _ in 0..3 {
            counter.count([key(Event::Request, 1), key(Event::Impression, 1)]).await;
        }
        counter.count([key(Event::Impression, 0)]).await;
        counter::drain(&mut redis, &world.db).await.unwrap();
        assert_eq!(stats(&world).await, [(0, 0, 1, 0), (1, 3, 3, 0)]);

        counter.count([key(Event::Click, 1), key(Event::Video("start"), 1)]).await;
        counter.count([key(Event::Video("start"), 1)]).await;
        counter::drain(&mut redis, &world.db).await.unwrap();
        counter::drain(&mut redis, &world.db).await.unwrap();
        assert_eq!(stats(&world).await, [(0, 0, 1, 0), (1, 3, 3, 1)]);
        let video = video_stat::Entity::find().one(&world.db).await.unwrap().unwrap();
        assert_eq!((video.event.as_str(), video.count), ("start", 2));

        let left: Vec<String> = redis.keys("{reoxide}:batch*").await.unwrap();
        assert!(left.is_empty(), "finished batches are removed: {left:?}");
        counter.close();
        task.await.unwrap();
    });
}

#[test]
fn the_last_views_of_a_deleted_banner_count_for_its_campaign() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "code").await;
        let (counter, task) = Counter::start(world.redis.clone(), world.db.clone());
        let mut redis = world.redis.clone();
        for _ in 0..2 {
            let video = key(Event::Video("start"), banner.id);
            counter.count([key(Event::Impression, banner.id), video]).await;
            counter::drain(&mut redis, &world.db).await.unwrap();
            // The second time, the events are still on their way.
            banner::Entity::delete_by_id(banner.id).exec(&world.db).await.unwrap();
        }
        let rows = ad_stat::Entity::find().all(&world.db).await.unwrap();
        let rows: Vec<_> = rows.iter().map(|row| (row.campaign_id, row.impressions)).collect();
        assert_eq!(rows, [(campaign.id, 2)]);
        let rows = video_stat::Entity::find().all(&world.db).await.unwrap();
        let rows: Vec<_> = rows.iter().map(|row| (row.campaign_id, row.count)).collect();
        assert_eq!(rows, [(campaign.id, 2)]);
        counter.close();
        task.await.unwrap();
    });
}

#[test]
fn what_postgres_refuses_does_not_hold_up_the_rest() {
    run(async |world| {
        let agency = world.agency().await;
        let tracker = tracker::ActiveModel {
            advertiser_id: Set(agency.advertiser.id),
            name: Set("Sale".into()),
            status: Set(ConversionStatus::Approved),
            kind: Set(TrackerKind::Sale),
            variable_method: Set(VariableMethod::Default),
            ..Default::default()
        };
        let tracker = tracker.insert(&world.db).await.unwrap();
        let variable = tracker_variable::ActiveModel {
            tracker_id: Set(tracker.id),
            name: Set("order".into()),
            data_type: Set(VariableType::String),
            ..Default::default()
        };
        let variable = variable.insert(&world.db).await.unwrap();
        let sale = |order: &str| {
            let conversion = Conversion {
                key: Uuid::now_v7(),
                tracker_id: tracker.id,
                ad_id: 1,
                zone_id: 9,
                at: Utc::now(),
                action: ConversionAction::Click,
                action_at: Utc::now(),
                window_seconds: 60,
                status: ConversionStatus::Approved,
                ip: "192.0.2.1".into(),
                visitor: Default::default(),
            };
            let values = vec![(variable.id, order.to_owned())];
            let values = Values { conversion: conversion.key, values };
            [Tracked::Conversion(conversion), Tracked::Values(values)]
        };
        let (counter, task) = Counter::start(world.redis.clone(), world.db.clone());
        let mut redis = world.redis.clone();
        counter.count([key(Event::Impression, 1)]).await;
        counter.track(sale("A1")).await;
        counter.track(sale("A\u{0}2")).await;
        counter.track(sale("A3")).await;
        // Not from this version of the server.
        let _: () = redis.rpush("{reoxide}:conversions", "{\"future\":1}").await.unwrap();
        counter::drain(&mut redis, &world.db).await.unwrap();
        counter.count([key(Event::Impression, 1)]).await;
        counter::drain(&mut redis, &world.db).await.unwrap();
        assert_eq!(stats(&world).await, [(1, 0, 2, 0)]);
        let values = conversion_value::Entity::find().all(&world.db).await.unwrap();
        let mut orders: Vec<_> = values.into_iter().map(|row| row.value).collect();
        orders.sort_unstable();
        assert_eq!(orders, ["A1", "A3"]);
        let refused: Vec<String> = redis.lrange("{reoxide}:refused", 0, -1).await.unwrap();
        assert_eq!(refused.len(), 2, "kept for whoever looks into it: {refused:?}");
        let left: Vec<String> = redis.keys("{reoxide}:batch*").await.unwrap();
        assert!(left.is_empty(), "{left:?}");
        counter.close();
        task.await.unwrap();
    });
}

#[test]
fn parallel_events_and_drains_lose_nothing() {
    run(async |world| {
        let (counter, task) = Counter::start(world.redis.clone(), world.db.clone());
        let counting = (0..2000).map(|i| {
            let counter = counter.clone();
            tokio::spawn(async move { counter.count([key(Event::Impression, i % 7)]).await })
        });
        let counting: Vec<_> = counting.collect();
        let draining: Vec<_> = (0..4)
            .map(|_| {
                let (mut redis, db) = (world.redis.clone(), world.db.clone());
                tokio::spawn(async move {
                    for _ in 0..10 {
                        counter::drain(&mut redis, &db).await.unwrap();
                    }
                })
            })
            .collect();
        for task in counting.into_iter().chain(draining) {
            task.await.unwrap();
        }
        counter.close();
        task.await.unwrap();
        counter::drain(&mut world.redis.clone(), &world.db).await.unwrap();
        let total: i64 = stats(&world).await.iter().map(|row| row.2).sum();
        assert_eq!(total, 2000);
    });
}

/// A Redis of its own, for tests in which it fails.
async fn fragile_redis() -> (ContainerAsync<Redis>, redis::aio::ConnectionManager) {
    let container = Redis::default().with_tag("8-alpine").start().await.unwrap();
    let port = container.get_host_port_ipv4(6379).await.unwrap();
    let client = redis::Client::open(format!("redis://127.0.0.1:{port}/0")).unwrap();
    let connection = client.get_connection_manager().await.unwrap();
    (container, connection)
}

#[test]
fn answers_that_got_lost_do_not_count_twice() {
    run(async |world| {
        let (container, mut redis) = fragile_redis().await;
        let (counter, task) = Counter::start(redis.clone(), world.db.clone());
        counter.count([key(Event::Impression, 1)]).await;
        // Redis receives what is sent while it hangs, but answers too late. So it is sent again.
        container.pause().await.unwrap();
        counter.count([key(Event::Impression, 1)]).await;
        counter.count([key(Event::Click, 1)]).await;
        // Who has nothing to count does not wait for others.
        let started = std::time::Instant::now();
        counter.count([]).await;
        assert!(started.elapsed() < std::time::Duration::from_millis(100));
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        container.unpause().await.unwrap();
        counter.close();
        task.await.unwrap();
        counter::drain(&mut redis, &world.db).await.unwrap();
        assert_eq!(stats(&world).await, [(1, 0, 2, 1)]);
    });
}

#[test]
fn the_last_events_are_kept_if_redis_is_gone() {
    run(async |world| {
        let (container, redis) = fragile_redis().await;
        let (counter, task) = Counter::start(redis, world.db.clone());
        container.stop().await.unwrap();
        counter.count([key(Event::Impression, 1), key(Event::Click, 1)]).await;
        counter.count([key(Event::Impression, 1)]).await;
        counter.close();
        task.await.unwrap();
        assert_eq!(stats(&world).await, [(1, 0, 2, 1)]);
    });
}

#[test]
fn a_crash_between_postgres_and_redis_does_not_count_twice() {
    run(async |world| {
        let (counter, task) = Counter::start(world.redis.clone(), world.db.clone());
        counter.count([key(Event::Impression, 1)]).await;
        counter.close();
        task.await.unwrap();
        let mut redis = world.redis.clone();

        // The batch was taken out of the queue and stored, but not yet removed from Redis.
        let id = Uuid::now_v7();
        let counts = format!("{{reoxide}}:batch:{id}:counts");
        let _: () = redis.rename("{reoxide}:counts", &counts).await.unwrap();
        let _: () = redis.copy(&counts, "backup", redis::CopyOptions::default()).await.unwrap();
        let _: () = redis.sadd("{reoxide}:batches", id.to_string()).await.unwrap();
        counter::drain(&mut redis, &world.db).await.unwrap();
        assert_eq!(stats(&world).await, [(1, 0, 1, 0)]);
        let _: () = redis.copy("backup", &counts, redis::CopyOptions::default()).await.unwrap();
        let _: () = redis.sadd("{reoxide}:batches", id.to_string()).await.unwrap();

        counter::drain(&mut redis, &world.db).await.unwrap();
        assert_eq!(stats(&world).await, [(1, 0, 1, 0)]);
        assert_eq!(stat_batch::Entity::find().count(&world.db).await.unwrap(), 1);
    });
}

#[test]
fn conversions_are_stored_with_their_values() {
    run(async |world| {
        let agency = world.agency().await;
        let tracker = tracker::ActiveModel {
            advertiser_id: Set(agency.advertiser.id),
            name: Set("Sale".into()),
            status: Set(ConversionStatus::Approved),
            kind: Set(TrackerKind::Sale),
            variable_method: Set(VariableMethod::Default),
            ..Default::default()
        };
        let tracker = tracker.insert(&world.db).await.unwrap();
        let variable = tracker_variable::ActiveModel {
            tracker_id: Set(tracker.id),
            name: Set("basket".into()),
            data_type: Set(VariableType::Numeric),
            ..Default::default()
        };
        let variable = variable.insert(&world.db).await.unwrap();
        let at: DateTime<Utc> = DateTime::from_timestamp(INTERVAL, 0).unwrap();
        let conversion = |tracker_id| Conversion {
            key: Uuid::new_v4(),
            tracker_id,
            ad_id: 5,
            zone_id: 9,
            at,
            action: ConversionAction::Click,
            action_at: at,
            window_seconds: 3600,
            status: ConversionStatus::Approved,
            ip: String::new(),
            visitor: Default::default(),
        };

        let (counter, task) = Counter::start(world.redis.clone(), world.db.clone());
        let (known, unknown) = (conversion(tracker.id), conversion(tracker.id + 1));
        let values = Values {
            conversion: known.key,
            values: vec![(variable.id, "12.50".into()), (variable.id + 1, "x".into())],
        };
        let events = [known.clone(), unknown].map(Tracked::Conversion);
        counter.track(events).await;
        counter.track([Tracked::Values(values)]).await;
        counter.close();
        task.await.unwrap();
        counter::drain(&mut world.redis.clone(), &world.db).await.unwrap();

        let stored = conversion::Entity::find().all(&world.db).await.unwrap();
        assert_eq!(stored.len(), 1, "a conversion of a deleted tracker is dropped");
        assert_eq!((stored[0].key, stored[0].banner_id), (known.key, 5));
        assert!(!stored[0].processed && !stored[0].counted);
        let values = conversion_value::Entity::find().all(&world.db).await.unwrap();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].value, "12.50");
    });
}

/// Postgres stores no time before 4713 BC, so it refuses events of such an interval.
fn ancient(event: Event) -> Key {
    Key { interval_start: -400_000_000_000, ..key(event, 1) }
}

#[test]
fn a_batch_that_postgres_refuses_waits_while_the_others_are_stored() {
    run(async |world| {
        let (counter, task) = Counter::start(world.redis.clone(), world.db.clone());
        let mut redis = world.redis.clone();
        // Not from this version of the server.
        let _: i64 = redis.hincr("{reoxide}:counts", "x:1:9:i", 1).await.unwrap();
        counter.count([key(Event::Impression, 1)]).await;
        counter::drain(&mut redis, &world.db).await.unwrap();
        assert_eq!(stats(&world).await, [(1, 0, 1, 0)]);

        counter.count([ancient(Event::Impression)]).await;
        counter::drain(&mut redis, &world.db).await.unwrap();
        counter.count([key(Event::Click, 1)]).await;
        counter::drain(&mut redis, &world.db).await.unwrap();
        assert_eq!(stats(&world).await, [(1, 0, 1, 1)]);
        let waiting: Vec<String> = redis.smembers("{reoxide}:batches").await.unwrap();
        assert_eq!(waiting.len(), 1, "kept for whoever looks into it");
        counter.close();
        task.await.unwrap();
    });
}

#[test]
fn events_wait_in_redis_while_postgres_cannot_be_reached() {
    run(async |world| {
        let (counter, task) = Counter::start(world.redis.clone(), world.db.clone());
        let mut redis = world.redis.clone();
        counter.count([key(Event::Impression, 1)]).await;
        let unreachable = sea_orm::DatabaseConnection::default();
        assert!(counter::drain(&mut redis, &unreachable).await.is_err());
        assert_eq!(stats(&world).await, []);
        counter::drain(&mut redis, &world.db).await.unwrap();
        assert_eq!(stats(&world).await, [(1, 0, 1, 0)]);
        counter.close();
        task.await.unwrap();
    });
}

#[test]
fn what_postgres_refuses_once_redis_is_gone_is_reported() {
    run(async |world| {
        let agency = world.agency().await;
        let tracker = tracker::ActiveModel {
            advertiser_id: Set(agency.advertiser.id),
            name: Set("Sale".into()),
            status: Set(ConversionStatus::Approved),
            kind: Set(TrackerKind::Sale),
            variable_method: Set(VariableMethod::Default),
            ..Default::default()
        };
        let tracker = tracker.insert(&world.db).await.unwrap();
        // Postgres takes no zero bytes in text.
        let conversion = Conversion {
            key: Uuid::now_v7(),
            tracker_id: tracker.id,
            ad_id: 1,
            zone_id: 9,
            at: Utc::now(),
            action: ConversionAction::Click,
            action_at: Utc::now(),
            window_seconds: 60,
            status: ConversionStatus::Approved,
            ip: "192.0.2.\u{0}".into(),
            visitor: Default::default(),
        };
        let (container, redis) = fragile_redis().await;
        container.stop().await.unwrap();
        // Two servers that stop, one after the other.
        let (counter, task) = Counter::start(redis.clone(), world.db.clone());
        counter.track([Tracked::Conversion(conversion)]).await;
        counter.close();
        task.await.unwrap();
        let (counter, task) = Counter::start(redis, world.db.clone());
        counter.count([ancient(Event::Click)]).await;
        counter.close();
        task.await.unwrap();

        assert_eq!(stats(&world).await, []);
        assert_eq!(conversion::Entity::find().count(&world.db).await.unwrap(), 0);
        let log = common::LOG.lock().clone();
        assert!(log.contains("conversions lost"), "{log}");
        assert!(log.contains("events lost"), "{log}");
    });
}

#[test]
fn values_that_arrive_after_their_conversion_was_judged_are_dropped() {
    run(async |world| {
        let agency = world.agency().await;
        let tracker = tracker::ActiveModel {
            advertiser_id: Set(agency.advertiser.id),
            name: Set("Sale".into()),
            status: Set(ConversionStatus::Approved),
            kind: Set(TrackerKind::Sale),
            variable_method: Set(VariableMethod::Default),
            ..Default::default()
        };
        let tracker = tracker.insert(&world.db).await.unwrap();
        let variable = tracker_variable::ActiveModel {
            tracker_id: Set(tracker.id),
            name: Set("basket".into()),
            data_type: Set(VariableType::Numeric),
            ..Default::default()
        };
        let variable = variable.insert(&world.db).await.unwrap();
        let conversion = Conversion {
            key: Uuid::now_v7(),
            tracker_id: tracker.id,
            ad_id: 5,
            zone_id: 9,
            at: Utc::now(),
            action: ConversionAction::Click,
            action_at: Utc::now(),
            window_seconds: 60,
            status: ConversionStatus::Approved,
            ip: String::new(),
            visitor: Default::default(),
        };
        let (counter, task) = Counter::start(world.redis.clone(), world.db.clone());
        let mut redis = world.redis.clone();
        counter.track([Tracked::Conversion(conversion.clone())]).await;
        counter::drain(&mut redis, &world.db).await.unwrap();
        let stored = conversion::Entity::find().one(&world.db).await.unwrap().unwrap();
        let mut judged = stored.into_active_model();
        judged.processed = Set(true);
        judged.update(&world.db).await.unwrap();

        let values = Values { conversion: conversion.key, values: vec![(variable.id, "7".into())] };
        counter.track([Tracked::Values(values)]).await;
        counter::drain(&mut redis, &world.db).await.unwrap();
        assert_eq!(conversion_value::Entity::find().count(&world.db).await.unwrap(), 0);
        counter.close();
        task.await.unwrap();
    });
}
