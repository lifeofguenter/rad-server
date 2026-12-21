//! Zones, banners, rules, trackers and the links between them.

mod common;

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use chrono::TimeDelta;
use common::{Agency, Client, Server, World, browser, eventually, run};
use futures_util::future::join_all;
use reoxide_entity::enums::{AccountKind, BannerKind, BannerStatus, Permission, ZoneKind};
use reoxide_entity::{
    account, ad_stat, audit_log, banner, banner_zone, campaign, campaign_tracker, campaign_zone,
    setting, upload, zone,
};
use reoxide_server::app::App;
use reoxide_server::options::Options;
use reoxide_server::storage::{Storage, StorageOptions};
use reqwest::{Method, Url};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel, PaginatorTrait, QueryOrder,
};
use serde_json::{Value, json};

struct Office {
    agency: Agency,
    server: Server,
    client: Client,
}

async fn office(world: &World) -> Office {
    office_with(world, |_| {}).await
}

async fn office_with(world: &World, change: impl FnOnce(&mut Options)) -> Office {
    let agency = world.agency().await;
    world.user(agency.manager.account_id, "anna", &[Permission::ManagerDelete]).await;
    let server = world.serve_with(change).await;
    let client = Client::login(&server, "anna").await;
    Office { agency, server, client }
}

impl Office {
    async fn campaign(&self, name: &str, more: Value) -> i64 {
        let mut form = json!({
            "advertiser_id": self.agency.advertiser.id, "name": name, "priority": 0, "weight": 1,
            "revenue_type": "cpm", "total_cap": 0, "session_cap": 0, "block_seconds": 0,
            "show_capped_without_cookie": false, "companion": false, "anonymous": false,
            "comments": "a secret note",
        });
        form.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        id(self.client.post("/campaigns", form).await.ok())
    }

    async fn zone(&self, name: &str, kind: &str, size: Option<(i32, i32)>) -> i64 {
        let form = json!({
            "website_id": self.agency.website.id, "name": name, "description": "", "kind": kind,
            "width": size.map(|size| size.0), "height": size.map(|size| size.1), "comments": "",
        });
        id(self.client.post("/zones", form).await.ok())
    }

    async fn html_banner(&self, campaign: i64, size: (i32, i32)) -> i64 {
        let form = json!({
            "campaign_id": campaign, "kind": "html", "name": "Banner", "weight": 1,
            "html": "<b>Buy!</b>", "width": size.0, "height": size.1,
        });
        id(self.client.upload(Method::POST, "/banners", form, None).await.ok())
    }

    /// Shows a banner to somebody, as soon as it is delivered.
    async fn view(&self, banner: i64) {
        let viewer = browser();
        let page = eventually(async || {
            let path = format!("/d/frame?bannerid={banner}");
            let page = self.server.get(&viewer, &path).await.text().await.unwrap();
            page.contains("/d/view?").then_some(page)
        });
        let page = page.await;
        let (_, rest) = page.split_once("/d/view?").unwrap();
        let query = rest.split('\'').next().unwrap().replace("&amp;", "&");
        self.server.get(&viewer, &format!("/d/view?{query}")).await;
    }
}

/// The campaigns that the views of a banner are stored for.
async fn views(world: &World, banner: i64) -> Vec<(i64, i64)> {
    let rows = ad_stat::Entity::find().all(&world.db).await.unwrap();
    let rows = rows.iter().filter(|row| row.banner_id == banner && row.impressions > 0);
    rows.map(|row| (row.campaign_id, row.impressions)).collect()
}

fn id(created: Value) -> i64 {
    created["id"].as_i64().unwrap()
}

async fn links(world: &World) -> Vec<(i64, i64)> {
    let rows = banner_zone::Entity::find().all(&world.db).await.unwrap();
    let mut links: Vec<_> = rows.iter().map(|row| (row.banner_id, row.zone_id)).collect();
    links.sort_unstable();
    links
}

#[test]
fn banners_follow_the_links_of_their_campaign() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let small = office.zone("Small", "banner", Some((468, 60))).await;
        office.zone("Large", "banner", Some((300, 250))).await;
        let any = office.zone("Any", "banner", None).await;
        office.zone("Text", "text", None).await;
        let path = format!("/campaigns/{campaign}/zones");

        let first = office.html_banner(campaign, (468, 60)).await;
        let offered = client.get(&path).await.ok();
        let fitting = offered[0]["zones"].as_array().unwrap().iter();
        let fitting: Vec<_> =
            fitting.filter(|zone| zone["fits"] == true).map(|zone| &zone["name"]).collect();
        assert_eq!(fitting, ["Any", "Small"]);
        assert_eq!(offered[0]["zones"].as_array().unwrap().len(), 4, "all can be linked");
        let change = json!({ "link": [small, any], "unlink": [] });
        assert_eq!(client.put(&path, change).await.ok()["linked"], 2);
        assert_eq!(links(&world).await, [(first, small), (first, any)]);

        // New banners go where the campaign goes, as far as they fit.
        let second = office.html_banner(campaign, (300, 250)).await;
        assert_eq!(links(&world).await, [(first, small), (first, any), (second, any)]);

        // A banner that changes its size changes its zones.
        let form = json!({
            "name": "Banner", "weight": 1, "html": "x", "width": 468, "height": 60
        });
        let banner = format!("/banners/{second}");
        client.upload(Method::PUT, &banner, form, None).await.ok();
        let both = [(first, small), (first, any), (second, small), (second, any)];
        assert_eq!(links(&world).await, both);

        // So does a zone.
        let form = json!({
            "name": "Small", "description": "", "kind": "banner", "width": 300, "height": 250,
            "comments": "",
        });
        client.put(&format!("/zones/{small}"), form).await.ok();
        assert_eq!(links(&world).await, [(first, any), (second, any)]);

        let change = json!({ "link": [], "unlink": [any] });
        client.put(&path, change).await.ok();
        assert!(links(&world).await.is_empty());
        office.server.stop(&world).await;
    });
}

#[test]
fn email_zones_show_one_campaign_at_a_time() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let zone = office.zone("Newsletter", "email", Some((468, 60))).await;
        let dated = |from: &str, to: &str| json!({ "starts_on": from, "ends_on": to });
        let open = office.campaign("Open", json!({})).await;
        let may = office.campaign("May", dated("2030-05-01", "2030-05-31")).await;
        let june = office.campaign("June", dated("2030-06-01", "2030-06-30")).await;
        let late = office.campaign("Late May", dated("2030-05-31", "2030-06-15")).await;
        let link = async |campaign: i64| {
            client.put(&format!("/zones/{zone}/campaigns/{campaign}"), json!({})).await
        };
        link(open).await.fails(409);
        link(may).await.ok();
        link(june).await.ok();
        link(late).await.fails(409);

        // Dates cannot be moved into each other afterwards either.
        let mut form = client.get(&format!("/campaigns/{june}")).await.ok();
        form["starts_on"] = json!("2030-05-20");
        client.put(&format!("/campaigns/{june}"), form).await.fails(409);
        let count = campaign_zone::Entity::find().count(&world.db).await.unwrap();
        assert_eq!(count, 2);
        let html = office.html_banner(may, (468, 60)).await;
        client.put(&format!("/zones/{zone}/banners/{html}"), json!({})).await.fails(409);
        office.server.stop(&world).await;
    });
}

fn archive() -> Vec<u8> {
    let page = "<html><head><meta name=\"ad.size\" content=\"width=300,height=250\">\
        <script>var clickTag = \"https://example.com/\";</script></head><body>Hi</body></html>";
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let files = [
        ("ad/index.html", page),
        ("ad/style.css", "b{color:red}"),
        ("ad/img/a b#100%+ü.svg", "<svg/>"),
    ];
    for (name, content) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

const GIF: &[u8] = b"GIF89a\x03\x00\x02\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff;";

#[test]
fn a_banner_is_only_saved_with_its_file() {
    run(async |world: World| {
        let bucket = world.bucket().await;
        // The files can be read there, but this server has the wrong key.
        let office = office_with(&world, |options| {
            bucket.use_it(options);
            options.storage.s3_secret_access_key = Some("wrong".into());
        })
        .await;
        let campaign = office.campaign("Summer", json!({})).await;
        let form = json!({ "campaign_id": campaign, "kind": "image", "name": "A", "weight": 1 });
        office.client.upload(Method::POST, "/banners", form, Some(GIF)).await.fails(500);
        assert_eq!(banner::Entity::find().count(&world.db).await.unwrap(), 0);
        office.server.stop(&world).await;
    });
}

#[test]
fn uploads_reach_the_viewer() {
    run(async |world: World| {
        let bucket = world.bucket().await;
        let office = office_with(&world, |options| bucket.use_it(options)).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let form = |kind: &str| {
            json!({
                "campaign_id": campaign, "kind": kind, "name": kind, "weight": 1,
                "click_url": "https://shop.example/",
            })
        };
        let post = async |form: Value, file: Option<&[u8]>| {
            client.upload(Method::POST, "/banners", form, file).await
        };
        let problem = post(form("image"), None).await.fails(422);
        assert!(problem["fields"]["file"].is_string(), "{problem}");
        let problem = post(form("image"), Some(b"<html>")).await.fails(422);
        assert!(problem["fields"]["file"].is_string(), "{problem}");
        let mut script = form("image");
        script["click_url"] = json!("javascript:alert(1)");
        post(script, Some(GIF)).await.fails(422);

        let image = id(post(form("image"), Some(GIF)).await.ok());
        let shown = client.get(&format!("/banners/{image}")).await.ok();
        assert_eq!((&shown["form"]["width"], &shown["form"]["height"]), (&json!(3), &json!(2)));
        let picture = shown["file_url"].as_str().unwrap().to_owned();
        let response = reqwest::get(&picture).await.unwrap();
        assert_eq!(response.headers()["content-type"], "image/gif");
        assert_eq!(response.headers()["cache-control"], "public, max-age=31536000, immutable");
        assert_eq!(response.bytes().await.unwrap(), GIF);

        let html5 = id(post(form("html5"), Some(&archive())).await.ok());
        let shown = client.get(&format!("/banners/{html5}")).await.ok();
        assert_eq!(shown["form"]["width"], 300);
        let viewer = browser();
        let ad = eventually(async || {
            let path = format!("/d/frame?bannerid={html5}");
            let page = office.server.get(&viewer, &path).await.text().await.unwrap();
            page.contains("/index.html?clickTag=").then_some(page)
        })
        .await;
        let attribute = |name: &str| {
            let (_, rest) = ad.split_once(&format!(" {name}='")).unwrap();
            rest.split('\'').next().unwrap().replace("&amp;", "&")
        };
        let sandbox = attribute("sandbox");
        assert!(sandbox.contains("scripts") && !sandbox.contains("same-origin"), "{sandbox}");
        let source = attribute("src");
        let page = reqwest::get(&source).await.unwrap();
        assert_eq!(page.headers()["content-type"], "text/html; charset=utf-8");
        assert!(page.text().await.unwrap().contains("reoxideParameter('clickTag'"));
        // What the page itself loads, as a browser writes these names. AWS reads the plus sign as
        // a space, other storage does not.
        let directory = source.split("/index.html").next().unwrap().to_owned();
        let status = async |url: &str| reqwest::get(url).await.unwrap().status().as_u16();
        for name in
            ["style.css", "img/a%20b%23100%25+%C3%BC.svg", "img/a%20b%23100%25%20%C3%BC.svg"]
        {
            assert_eq!(status(&format!("{directory}/{name}")).await, 200, "{name}");
        }

        // The preview shows the same, but counts nothing and cannot reach the admin.
        let preview = format!("{}/api/banners/{html5}/preview", office.server.url);
        let preview = client.http.get(preview).send().await.unwrap();
        let policy = preview.headers()["content-security-policy"].to_str().unwrap().to_owned();
        assert!(policy.contains("sandbox") && !policy.contains("allow-same-origin"), "{policy}");
        // Its links open a window of their own, so nothing in it needs to replace the admin.
        assert!(!policy.contains("allow-top-navigation"), "{policy}");
        let preview = preview.text().await.unwrap();
        assert!(preview.contains("/index.html") && !preview.contains("/d/view"), "{preview}");

        // The same content is stored once, and no longer than it is used.
        let twin = id(post(form("image"), Some(GIF)).await.ok());
        assert_eq!(upload::Entity::find().count(&world.db).await.unwrap(), 2);
        let now = chrono::Utc::now();
        let clean = async |hours: i64, storage: &StorageOptions| {
            let (storage, now) = (Storage::new(storage).unwrap(), now + TimeDelta::hours(hours));
            reoxide_server::maintenance::delete_unused_files(&world.db, &storage, now).await
        };
        let style = format!("{directory}/style.css");
        let left_after = async |hours: i64| {
            clean(hours, &bucket.options()).await.unwrap();
            let known = upload::Entity::find().count(&world.db).await.unwrap();
            (known, status(&picture).await, status(&source).await, status(&style).await)
        };
        let all = (2, 200, 200, 200);
        client.delete(&format!("/banners/{image}")).await.ok();
        assert_eq!(left_after(100).await, all, "another banner uses the picture");
        // However old a file is: open pages still show it, and somebody may be copying the banner
        // right now.
        client.delete(&format!("/banners/{twin}")).await.ok();
        assert_eq!(left_after(200).await, all, "it was in use until now");
        assert_eq!(left_after(223).await, all);
        let again = id(post(form("image"), Some(GIF)).await.ok());
        assert_eq!(left_after(225).await, all, "it is in use again");
        client.delete(&format!("/banners/{again}")).await.ok();
        assert_eq!(left_after(300).await, all);
        assert_eq!(left_after(325).await, (1, 404, 200, 200));
        client.delete(&format!("/banners/{html5}")).await.ok();
        assert_eq!(left_after(400).await, (1, 404, 200, 200));
        let unreachable =
            StorageOptions { s3_endpoint: Some("http://127.0.0.1:9".into()), ..bucket.options() };
        clean(425, &unreachable).await.unwrap_err();
        assert_eq!(left_after(426).await, (0, 404, 404, 404), "what failed is done later");
        office.server.stop(&world).await;
    });
}

#[test]
fn a_video_can_be_uploaded() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let bucket = world.bucket().await;
        let office = office_with(&world, |options| bucket.use_it(options)).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let mp4 = [b"\0\0\0\x18ftypisom".as_slice(), &[7; 5000]].concat();
        let webm = [b"\x1a\x45\xdf\xa3\x93\x42\x82\x84webm".as_slice(), &[7; 5000]].concat();
        let form = |kind: &str, video: Value| json!({ "campaign_id": campaign, "kind": kind, "name": kind, "weight": 1, "video": video });
        let upload = json!({ "source": "upload", "duration_seconds": 10 });
        let post = async |form: Value, files: &[(&'static str, &[u8])]| {
            client.upload_files(Method::POST, "/banners", form, files).await
        };
        let problem = post(form("video_inline", upload.clone()), &[]).await.fails(422);
        assert_eq!(problem["fields"], json!({ "video_file": "Required" }));
        let wrong = [("video_file", b"<html>".as_slice())];
        let problem = post(form("video_inline", upload.clone()), &wrong).await.fails(422);
        assert_eq!(problem["fields"]["video_file"], "Only MP4 and WebM videos can be used");

        let files = [("video_file", mp4.as_slice())];
        let inline = id(post(form("video_inline", upload.clone()), &files).await.ok());
        let shown = async |banner: i64| client.get(&format!("/banners/{banner}")).await.ok();
        let view = shown(inline).await;
        assert_eq!(view["form"]["video"]["file_url"], "");
        let first = view["video_url"].as_str().unwrap().to_owned();
        let stored = reqwest::get(&first).await.unwrap();
        assert_eq!(stored.headers()["content-type"], "video/mp4");
        assert_eq!(stored.bytes().await.unwrap(), mp4);

        // What a player gets.
        let viewer = browser();
        let vast = async |banner: i64, expected: &str| {
            eventually(async || {
                let path = format!("/d/vast?bannerid={banner}");
                let document = office.server.get(&viewer, &path).await.text().await.unwrap();
                document.contains(expected).then_some(document)
            })
            .await
        };
        let document = vast(inline, &first).await;
        assert!(document.contains("type=\"video/mp4\""), "{document}");

        // Saved without a file, it keeps its video. Another one takes its place.
        let path = format!("/banners/{inline}");
        let mut again = view["form"].clone();
        again["name"] = json!("Renamed");
        let saved = client.upload(Method::PUT, &path, again.clone(), None).await.ok();
        assert_eq!(saved["video_url"], first.as_str());
        let files = [("video_file", webm.as_slice())];
        let saved = client.upload_files(Method::PUT, &path, again.clone(), &files).await.ok();
        let second = saved["video_url"].as_str().unwrap().to_owned();
        assert!(second.ends_with(".webm"), "{second}");
        assert!(vast(inline, &second).await.contains("type=\"video/webm\""));

        // An image above a video, both uploaded. More at once than there is room for.
        let overlay = json!({
            "source": "upload", "duration_seconds": 10, "overlay": { "format": "image" },
        });
        let files = [("file", GIF), ("video_file", mp4.as_slice())];
        let many = (0..12).map(|_| post(form("video_overlay", overlay.clone()), &files));
        let many = tokio::time::timeout(Duration::from_secs(60), join_all(many)).await;
        let overlays: Vec<i64> =
            many.expect("they wait for each other").into_iter().map(|done| id(done.ok())).collect();
        let document = vast(overlays[0], &first).await;
        assert!(document.contains(".gif"), "{document}");
        let copy =
            id(client.post(&format!("/banners/{}/copies", overlays[0]), json!({})).await.ok());
        assert_eq!(shown(copy).await["video_url"], first.as_str());

        // With an address instead, the file is of no use any more.
        again["video"]["source"] = json!("url");
        again["video"]["file_url"] = json!("https://cdn.example/ad.mp4");
        let saved = client.upload(Method::PUT, &path, again, None).await.ok();
        assert_eq!(saved["video_url"], Value::Null);
        let storage = Storage::new(&bucket.options()).unwrap();
        for days in [1, 3] {
            let later = chrono::Utc::now() + TimeDelta::days(days);
            let clean =
                reoxide_server::maintenance::delete_unused_files(&world.db, &storage, later);
            clean.await.unwrap();
        }
        assert_eq!(reqwest::get(&second).await.unwrap().status(), 404, "nobody uses it");
        assert_eq!(reqwest::get(&first).await.unwrap().status(), 200, "the overlays do");
        office.server.stop(&world).await;
    });
}

/// Stands in for MaxMind: one account, and a limit for downloads.
#[derive(Default)]
struct MaxMindServer {
    published: parking_lot::Mutex<String>,
    downloads: AtomicU32,
    is_exhausted: AtomicBool,
}

impl MaxMindServer {
    async fn start(self: &Arc<Self>) -> String {
        use axum::extract::State;
        use axum::http::{HeaderMap, Method, StatusCode};
        let download = async |State(this): State<Arc<Self>>, method: Method, headers: HeaderMap| {
            // 42:right-key
            if headers.get("authorization").is_none_or(|value| value != "Basic NDI6cmlnaHQta2V5") {
                return Err(StatusCode::UNAUTHORIZED);
            }
            let published = this.published.lock().clone();
            if method == Method::HEAD {
                return Ok(([("last-modified", published)], Vec::new()));
            }
            if this.is_exhausted.load(Ordering::Relaxed) {
                return Err(StatusCode::TOO_MANY_REQUESTS);
            }
            this.downloads.fetch_add(1, Ordering::Relaxed);
            let database = include_bytes!("data/maxmind/GeoIP2-City-Test.mmdb").as_slice();
            let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            let mut archive = tar::Builder::new(gzip);
            for (name, content) in
                [("LICENSE.txt", b"text".as_slice()), ("GeoLite2-City.mmdb", database)]
            {
                let mut header = tar::Header::new_gnu();
                header.set_size(content.len() as u64);
                header.set_mode(0o644);
                let path = format!("GeoLite2-City_20261218/{name}");
                archive.append_data(&mut header, path, content).unwrap();
            }
            Ok(([("last-modified", published)], archive.into_inner().unwrap().finish().unwrap()))
        };
        let path = "/geoip/databases/GeoLite2-City/download";
        let router = axum::Router::new().route(path, axum::routing::get(download));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, router.with_state(self.clone())).into_future());
        url
    }
}

#[test]
fn rules_about_places_need_no_more_than_an_account_at_maxmind() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let maxmind = Arc::new(MaxMindServer::default());
        *maxmind.published.lock() = "Fri, 18 Dec 2026 10:00:00 GMT".into();
        let maxmind_url = maxmind.start().await;
        let bucket = world.bucket().await;
        let mut options = None;
        let office = office_with(&world, |changed| {
            bucket.use_it(changed);
            changed.maxmind_url = maxmind_url;
            options = Some(changed.clone());
        })
        .await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let path = "/settings/geotargeting";
        let known = async || office.client.get("/session").await.ok()["features"]["geo"].clone();
        let account = |id: &str, key: &str| json!({ "account_id": id, "license_key": key });

        office.client.get(path).await.fails(403);
        office.client.put(path, account("42", "right-key")).await.fails(403);
        assert_eq!(known().await, json!([]));
        assert_eq!(root.get(path).await.ok()["databases"], json!([]));
        for (id, key, field) in [
            ("42", "", "license_key"),
            ("", "right-key", "account_id"),
            ("42", "wrong-key", "license_key"),
        ] {
            let problem = root.put(path, account(id, key)).await.fails(422);
            assert!(problem["fields"][field].is_string(), "{problem}");
        }
        assert_eq!(known().await, json!([]));

        let view = root.put(path, account("42", "right-key")).await.ok();
        assert_eq!(view["databases"][0]["state"], "open", "{view}");
        assert_eq!((&view["account_id"], &view["has_license_key"]), (&json!("42"), &json!(true)));
        assert_eq!(known().await, json!(["country", "city"]));

        // Delivery knows where viewers are. The networks in MaxMind's test database are smaller than
        // what is left of an anonymised address.
        let mut logging = root.get("/settings").await.ok()["settings"]["logging"].clone();
        logging["anonymise_ip"] = json!(false);
        root.put("/settings", json!({ "logging": logging })).await.ok();
        let campaign = office.campaign("Summer", json!({})).await;
        let banner = office.html_banner(campaign, (468, 60)).await;
        let rules = json!({
            "rules": [{ "logical": "and", "type": "country", "op": "any_of", "values": ["GB"] }],
            "total_cap": 0, "session_cap": 0, "block_seconds": 0,
        });
        office.client.put(&format!("/banners/{banner}/rules"), rules).await.ok();
        let viewer = browser();
        let sees = async |address: &str| {
            let url = format!("{}/d/frame?bannerid={banner}", office.server.url);
            let page = viewer.get(url).header("x-forwarded-for", address).send().await.unwrap();
            page.text().await.unwrap().contains("Buy!").then_some(())
        };
        eventually(async || sees("2.125.160.217").await).await;
        assert_eq!(sees("216.160.83.57").await, None, "an address in the US");

        // Neither the key nor the database can be read by those who may not have them.
        let row = || async {
            let row = setting::Entity::find_by_id("maxmind").one(&world.db).await.unwrap();
            row.map_or(Value::Null, |row| row.value)
        };
        let stored = row().await;
        let audited = audit_log::Entity::find().all(&world.db).await.unwrap();
        for text in [view.to_string(), stored.to_string(), format!("{audited:?}")] {
            assert!(!text.contains("right-key"), "{text}");
        }
        let files = options.as_ref().unwrap().files_url.clone();
        let in_bucket = |row: &Value| -> Url {
            format!("{files}/{}", row["file"].as_str().unwrap()).parse().unwrap()
        };
        let first = in_bucket(&stored);
        let sealed = reqwest::get(first.clone()).await.unwrap().bytes().await.unwrap();
        assert!(sealed.len() > 10_000);
        assert!(!sealed.windows(11).any(|part| part == b"MaxMind.com"));

        // Another server takes it from the bucket. It looks for a newer one once a day.
        let (app, _task) = App::start(options.clone().unwrap()).await.unwrap();
        assert_eq!(app.geo.load().describe().len(), 1);
        let downloads = || maxmind.downloads.load(Ordering::Relaxed);
        let after = async |hours: i64| {
            let later = chrono::Utc::now() + TimeDelta::hours(hours);
            reoxide_server::maxmind::update_if_due(&app, later).await
        };
        after(23).await.unwrap();
        after(25).await.unwrap();
        assert_eq!(downloads(), 1, "there is no newer one");
        *maxmind.published.lock() = "Tue, 22 Dec 2026 10:00:00 GMT".into();
        maxmind.is_exhausted.store(true, Ordering::Relaxed);
        after(25).await.unwrap_err();
        let view = root.get(path).await.ok();
        assert_eq!(view["problem"], "MaxMind allows no more downloads today");
        assert_eq!(view["databases"][0]["state"], "open", "the old one stays");
        maxmind.is_exhausted.store(false, Ordering::Relaxed);
        after(25).await.unwrap();
        assert_eq!(downloads(), 1, "it has just tried");
        after(50).await.unwrap();
        assert_eq!(downloads(), 2);
        let second = in_bucket(&row().await);
        assert_ne!(first, second);
        let status = async |url: &Url| reqwest::get(url.clone()).await.unwrap().status().as_u16();
        assert_eq!((status(&first).await, status(&second).await), (404, 200));

        // Saved again without the key, which nobody sees.
        root.put(path, account("42", "")).await.ok();
        assert_eq!(root.put(path, account("", "")).await.ok()["databases"], json!([]));
        assert_eq!(known().await, json!([]));
        assert_eq!((row().await, status(&second).await), (Value::Null, 404));
        office.server.stop(&world).await;
    });
}

#[test]
fn an_account_at_maxmind_can_come_with_the_server_and_then_stays() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let maxmind = Arc::new(MaxMindServer::default());
        *maxmind.published.lock() = "Fri, 18 Dec 2026 10:00:00 GMT".into();
        let maxmind_url = maxmind.start().await;
        let bucket = world.bucket().await;
        let mut options = None;
        let office = office_with(&world, |changed| {
            bucket.use_it(changed);
            changed.maxmind_url = maxmind_url;
            changed.maxmind_account_id = Some("42".into());
            changed.maxmind_license_key = Some("right-key".into());
            options = Some(changed.clone());
        })
        .await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let path = "/settings/geotargeting";

        // It is downloaded at the start, without waiting for maintenance.
        let view = eventually(async || {
            let view = root.get(path).await.ok();
            (view["databases"][0]["state"] == "open").then_some(view)
        })
        .await;
        assert_eq!(view["account_id"], "42", "{view}");
        assert_eq!((&view["has_license_key"], &view["is_fixed"]), (&json!(true), &json!(true)));
        assert!(view["checked_at"].is_string(), "{view}");
        assert!(!view.to_string().contains("right-key"));
        let known = async || office.client.get("/session").await.ok()["features"]["geo"].clone();
        eventually(async || (known().await == json!(["country", "city"])).then_some(())).await;
        for form in [
            json!({ "account_id": "7", "license_key": "other" }),
            json!({ "account_id": "", "license_key": "" }),
        ] {
            let problem = root.put(path, form).await.fails(409);
            assert_eq!(problem["message"], "Set where the server is started");
        }
        assert_eq!(root.get(path).await.ok()["account_id"], "42");
        assert_eq!(maxmind.downloads.load(Ordering::Relaxed), 1);

        // Another key for the same account is used with the next check, and its problem is shown.
        let mut wrong = options.clone().unwrap();
        wrong.maxmind_license_key = Some("wrong-key".into());
        let (app, _task) = App::start(wrong).await.unwrap();
        let later = chrono::Utc::now() + TimeDelta::days(2);
        reoxide_server::maxmind::update_if_due(&app, later).await.unwrap_err();
        let view = root.get(path).await.ok();
        assert_eq!(view["problem"], "MaxMind does not accept this account ID and license key");
        assert_eq!(view["databases"][0]["state"], "open", "the old one stays");

        // Another account is tried at once, and nothing of the old one is shown until then.
        let mut other = options.unwrap();
        other.maxmind_account_id = Some("43".into());
        let (app, _task) = App::start(other).await.unwrap();
        let now = chrono::Utc::now();
        reoxide_server::maxmind::update_if_due(&app, now).await.unwrap_err();
        let stored = setting::Entity::find_by_id("maxmind").one(&world.db).await.unwrap().unwrap();
        assert_eq!(stored.value["account_id"], "43");
        let view = root.get(path).await.ok();
        assert_eq!((&view["problem"], &view["checked_at"]), (&json!(""), &Value::Null), "{view}");
        office.server.stop(&world).await;
    });
}

#[test]
fn a_sender_that_comes_with_the_server_cannot_be_changed_in_the_admin() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let office = office_with(&world, |changed| {
            changed.smtp_from = Some("Ad Operations <ads@server.example>".parse().unwrap());
        })
        .await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let view = root.get("/settings").await.ok();
        assert_eq!(view["fixed_sender"], "Ad Operations <ads@server.example>", "{view}");
        let mut email = view["settings"]["email"].clone();
        email["log_outgoing"] = json!(false);
        root.put("/settings", json!({ "email": email.clone() })).await.ok();
        for (name, value) in [("from_name", "Somebody"), ("from_address", "other@example.com")] {
            let mut changed = email.clone();
            changed[name] = json!(value);
            let problem = root.put("/settings", json!({ "email": changed })).await.fails(422);
            assert_eq!(problem["fields"][name], "Set where the server is started", "{problem}");
        }
        let view = root.get("/settings").await.ok();
        assert_eq!(view["settings"]["email"], email);
        office.server.stop(&world).await;
    });
}

#[test]
fn views_stay_with_the_campaign_that_got_them() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let office = office(&world).await;
        let client = &office.client;
        let spring = office.campaign("Spring", json!({})).await;
        let summer = office.campaign("Summer", json!({})).await;
        let moved = office.html_banner(spring, (468, 60)).await;
        let deleted = office.html_banner(spring, (468, 60)).await;
        // None of this has reached the database when the banners change.
        office.view(moved).await;
        office.view(deleted).await;
        let target = json!({ "campaign_id": summer });
        client.put(&format!("/banners/{moved}/campaign"), target).await.ok();
        client.delete(&format!("/banners/{deleted}")).await.ok();
        office.server.stop(&world).await;

        assert_eq!(views(&world, moved).await, [(spring, 1)]);
        assert_eq!(views(&world, deleted).await, [(spring, 1)]);
    });
}

#[test]
fn views_stay_when_everything_around_a_banner_is_deleted() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let office = office(&world).await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let (advertiser, manager) = (office.agency.advertiser.id, office.agency.manager.id);
        let mut seen = Vec::new();
        for what in ["campaign", "advertiser", "manager"] {
            let advertiser = if what == "manager" {
                let form = json!({
                    "name": "Second", "contact": "Someone", "email": "someone@example.com",
                    "report": false, "report_interval": 7, "report_status_changes": false,
                    "one_campaign_per_page": false, "comments": "",
                });
                id(office.client.post("/advertisers", form).await.ok())
            } else {
                advertiser
            };
            let form = json!({ "advertiser_id": advertiser });
            let campaign = office.campaign(what, form).await;
            let banner = office.html_banner(campaign, (468, 60)).await;
            office.view(banner).await;
            match what {
                "campaign" => office.client.delete(&format!("/campaigns/{campaign}")).await.ok(),
                "advertiser" => {
                    office.client.delete(&format!("/advertisers/{advertiser}")).await.ok()
                }
                _ => root.delete(&format!("/managers/{manager}")).await.ok(),
            };
            seen.push((what, banner, campaign));
        }
        office.server.stop(&world).await;
        for (what, banner, campaign) in seen {
            assert_eq!(views(&world, banner).await, [(campaign, 1)], "{what}");
        }
    });
}

#[test]
fn rules_are_checked_and_copied() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let first = office.html_banner(campaign, (0, 0)).await;
        let second = office.html_banner(campaign, (0, 0)).await;
        let set =
            json!({ "website_id": null, "name": "Nordic", "description": "", "comments": "" });
        let set = id(client.post("/rule-sets", set).await.ok());
        let countries = json!({
            "logical": "and", "type": "country", "op": "any_of", "values": ["SE", "NO"]
        });
        let rules = json!({ "rules": [countries] });
        client.put(&format!("/rule-sets/{set}/rules"), rules).await.ok();
        let refers = |ids: &[i64]| {
            json!({
                "logical": "and", "type": "rule_set", "op": "any_of", "ids": ids
            })
        };
        let nested = json!({ "rules": [refers(&[set])] });
        client.put(&format!("/rule-sets/{set}/rules"), nested).await.fails(422);

        let path = format!("/banners/{first}/rules");
        let form = |rules: Value| {
            json!({
                "rules": rules, "total_cap": 3, "session_cap": 0, "block_seconds": 60
            })
        };
        let source = json!({ "logical": "and", "type": "source", "op": "is", "value": "x" });
        client.put(&path, form(json!([refers(&[set + 1])]))).await.fails(422);
        let broken = json!({ "logical": "and", "type": "ip", "op": "within", "value": "nowhere" });
        client.put(&path, form(json!([broken]))).await.fails(422);
        client.put(&path, form(json!([refers(&[set]), source]))).await.ok();
        let copy = json!({ "banner_ids": [second] });
        client.post(&format!("{path}/copies"), copy).await.ok();
        let copied = client.get(&format!("/banners/{second}/rules")).await.ok();
        assert_eq!(
            (&copied["total_cap"], copied["rules"].as_array().unwrap().len()),
            (&json!(3), 2)
        );
        assert_eq!(client.get("/rule-sets").await.ok()[0]["used_by"], 2);

        client.delete(&format!("/rule-sets/{set}")).await.ok();
        let left = client.get(&path).await.ok();
        assert_eq!(left["rules"], json!([source]), "only the rule about the set is gone");

        // The banner is shown where its rule allows it, and nowhere else.
        let viewer = browser();
        let is_shown = async |source: &str| {
            let path = format!("/d/frame?bannerid={first}&source={source}");
            office.server.get(&viewer, &path).await.text().await.unwrap().contains("Buy!")
        };
        // For a moment the delivery may still know the banner without its rules.
        eventually(async || (is_shown("x").await && !is_shown("y").await).then_some(())).await;
        office.server.stop(&world).await;
    });
}

#[test]
fn rule_sets_of_a_website_go_with_it() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let banner = office.html_banner(campaign, (0, 0)).await;
        let website = office.agency.website.id;
        let mut sets = Vec::new();
        for website in [json!(website), json!(null)] {
            let set = json!({
                "website_id": website, "name": "Set", "description": "", "comments": "",
            });
            let set = id(client.post("/rule-sets", set).await.ok());
            let rule = json!({ "logical": "and", "type": "source", "op": "is", "value": "x" });
            client.put(&format!("/rule-sets/{set}/rules"), json!({ "rules": [rule] })).await.ok();
            sets.push(set);
        }
        let refers = |ids: &[i64]| json!([{ "logical": "and", "type": "rule_set", "op": "any_of", "ids": ids }]);
        let path = format!("/banners/{banner}/rules");
        let form = json!({
            "rules": refers(&sets), "total_cap": 0, "session_cap": 0, "block_seconds": 0,
        });
        client.put(&path, form).await.ok();
        client.delete(&format!("/websites/{website}")).await.ok();
        let mut left = client.get(&path).await.ok();
        assert_eq!(left["rules"], refers(&sets[1..]), "the shared set is still there");
        // Otherwise nobody could save the rules any more.
        left["session_cap"] = json!(1);
        client.put(&path, left).await.ok();
        office.server.stop(&world).await;
    });
}

#[test]
fn companions_stay_in_their_campaign() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Video", json!({})).await;
        let other = office.campaign("Other", json!({})).await;
        let companion = office.html_banner(campaign, (300, 250)).await;
        let form = json!({
            "campaign_id": campaign, "kind": "video_inline", "name": "Video", "weight": 1,
            "video": {
                "source": "url", "file_url": "https://cdn.example/a.mp4", "media_type": "video/mp4",
                "duration_seconds": 10, "companion_id": companion,
            },
        });
        let video = id(client.upload(Method::POST, "/banners", form, None).await.ok());
        let companion_of = async |banner: i64| {
            let row = banner::Entity::find_by_id(banner).one(&world.db).await.unwrap().unwrap();
            row.video.unwrap()["companion_id"].as_i64()
        };
        assert_eq!(companion_of(video).await, Some(companion));

        let path = format!("/campaigns/{campaign}/copies");
        let copied = id(client.post(&path, json!({})).await.ok());
        let rows = banner::Entity::find().all(&world.db).await.unwrap();
        let copy = |kind: BannerKind| {
            rows.iter().find(|row| row.campaign_id == copied && row.kind == kind).unwrap().id
        };
        let expected = Some(copy(BannerKind::Html));
        assert_eq!(companion_of(copy(BannerKind::VideoInline)).await, expected);

        let target = json!({ "campaign_id": other });
        client.put(&format!("/banners/{companion}/campaign"), target.clone()).await.ok();
        assert_eq!(companion_of(video).await, None, "it has gone");
        let moved = copy(BannerKind::VideoInline);
        client.put(&format!("/banners/{moved}/campaign"), target).await.ok();
        assert_eq!(companion_of(moved).await, None, "it was left behind");
        office.server.stop(&world).await;
    });
}

#[test]
fn trackers_and_their_variables() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let early = office.campaign("Early", json!({})).await;
        let form = json!({
            "advertiser_id": office.agency.advertiser.id, "name": "Shop", "description": "",
            "status": "approved", "kind": "sale", "view_window": 60, "click_window": 120,
            "link_campaigns": true,
        });
        let mut wrong = form.clone();
        wrong["status"] = json!("duplicate");
        client.post("/trackers", wrong).await.fails(422);
        let tracker = id(client.post("/trackers", form).await.ok());

        // New campaigns are linked by themselves, others by hand.
        let late = office.campaign("Late", json!({})).await;
        let linked = client.get(&format!("/campaigns/{late}/trackers")).await.ok();
        assert_eq!(
            (&linked["click_window"], &linked["trackers"][0]["linked"]),
            (&json!(120), &json!(true))
        );
        let path = format!("/trackers/{tracker}/campaigns");
        let both = json!({ "links": [
            { "id": early, "status": "pending" }, { "id": late, "status": "approved" },
        ] });
        client.put(&path, both).await.ok();
        let shown = client.get(&path).await.ok();
        assert_eq!((&shown[0]["name"], &shown[0]["status"]), (&json!("Early"), &json!("pending")));

        let path = format!("/trackers/{tracker}/variables");
        let variable = |id: Value, name: &str, is_unique: bool| {
            json!({
                "id": id, "name": name, "description": "", "data_type": "numeric",
                "purpose": "basket_value", "reject_if_empty": false, "is_unique": is_unique,
                "unique_window": 0, "code": "", "hidden": true,
                "websites": [office.agency.website.id],
            })
        };
        let form = |variables: Value| json!({ "variable_method": "js", "variables": variables });
        let invalid = [
            json!([variable(json!(null), "1st", false)]),
            json!([variable(json!(null), "a", false), variable(json!(null), "a", false)]),
            json!([variable(json!(null), "a", true), variable(json!(null), "b", true)]),
            // Names the tag itself uses.
            json!([variable(json!(null), "trackerid", false)]),
            json!([variable(json!(null), "conversion", false)]),
        ];
        for variables in invalid {
            client.put(&path, form(variables)).await.fails(422);
        }
        let new =
            json!([variable(json!(null), "total", true), variable(json!(null), "tax", false)]);
        let saved = client.put(&path, form(new)).await.ok();
        let kept = saved["variables"][0]["id"].clone();
        assert_eq!(saved["variables"][0]["websites"], json!([office.agency.website.id]));
        let changed = json!([variable(kept.clone(), "amount", true)]);
        let saved = client.put(&path, form(changed)).await.ok();
        assert_eq!(saved["variables"].as_array().unwrap().len(), 1);
        assert_eq!(
            (&saved["variables"][0]["id"], &saved["variables"][0]["name"]),
            (&kept, &json!("amount"))
        );

        let codes = json!({ "codes": [
            { "code": "<b>1</b>", "paused": false }, { "code": " ", "paused": false },
            { "code": "<b>2</b>", "paused": true },
        ] });
        client.put(&format!("/trackers/{tracker}/codes"), codes).await.ok();
        let copy = id(client.post(&format!("/trackers/{tracker}/copies"), json!({})).await.ok());
        let codes = client.get(&format!("/trackers/{copy}/codes")).await.ok();
        assert_eq!(codes["codes"].as_array().unwrap().len(), 2);
        let variables = client.get(&format!("/trackers/{copy}/variables")).await.ok();
        assert_eq!(variables["variables"][0]["name"], "amount");
        assert_ne!(variables["variables"][0]["id"], kept);
        client.delete(&format!("/trackers/{tracker}")).await.ok();
        office.server.stop(&world).await;
    });
}

#[test]
fn campaigns_say_how_many_banners_they_have() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let summer = office.campaign("Summer", json!({})).await;
        let winter = office.campaign("Winter", json!({})).await;
        for _ in 0..2 {
            office.html_banner(summer, (468, 60)).await;
        }
        let listed = client.get("/campaigns").await.ok();
        let counts: Vec<_> =
            listed.as_array().unwrap().iter().map(|row| (&row["id"], &row["banners"])).collect();
        assert_eq!(counts, [(&json!(summer), &json!(2)), (&json!(winter), &json!(0))]);
        assert_eq!(client.get(&format!("/campaigns/{summer}")).await.ok()["banners"], 2);
        office.server.stop(&world).await;
    });
}

#[test]
fn campaigns_only_use_trackers_of_their_advertiser() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let second = json!({
            "name": "Second", "contact": "Someone", "email": "someone@example.com",
            "report": false, "report_interval": 7, "report_status_changes": false,
            "one_campaign_per_page": false, "comments": "",
        });
        let second = id(client.post("/advertisers", second).await.ok());
        let form = |advertiser: i64, name: &str| {
            json!({
                "advertiser_id": advertiser, "name": name, "description": "", "kind": "sale",
                "status": "approved", "view_window": 0, "click_window": 60,
                "link_campaigns": false,
            })
        };
        let first = office.agency.advertiser.id;
        let mine = id(client.post("/trackers", form(first, "Mine")).await.ok());
        let theirs = id(client.post("/trackers", form(second, "Theirs")).await.ok());
        let path = format!("/trackers/{mine}");
        client.put(&path, form(first, "Shop")).await.ok();
        assert_eq!(client.get(&path).await.ok()["name"], "Shop");
        let listed = client.get(&format!("/trackers?advertiser_id={first}")).await.ok();
        assert_eq!((listed.as_array().unwrap().len(), &listed[0]["id"]), (1, &json!(mine)));

        let campaign = office.campaign("Summer", json!({})).await;
        let path = format!("/campaigns/{campaign}/trackers");
        let link = |id: i64| json!({ "id": id, "status": "pending" });
        let form = |window: i32, links: Value| json!({ "view_window": window, "click_window": 7200, "links": links });
        client.put(&path, form(30, json!([link(mine)]))).await.ok();
        client.put(&path, form(-1, json!([]))).await.fails(422);
        // All or nothing: the campaign keeps the link and the windows it had.
        client.put(&path, form(99, json!([link(mine), link(theirs)]))).await.fails(404);
        let shown = client.get(&path).await.ok();
        assert_eq!((&shown["view_window"], &shown["click_window"]), (&json!(30), &json!(7200)));
        assert_eq!(shown["trackers"].as_array().unwrap().len(), 1);
        assert_eq!(
            (&shown["trackers"][0]["linked"], &shown["trackers"][0]["status"]),
            (&json!(true), &json!("pending"))
        );

        let moving = json!({ "advertiser_id": second });
        client.put(&format!("/campaigns/{campaign}/advertiser"), moving).await.ok();
        let links = campaign_tracker::Entity::find().count(&world.db).await.unwrap();
        assert_eq!(links, 0, "trackers stay with their advertiser");
        let moved = campaign::Entity::find_by_id(campaign).one(&world.db).await.unwrap();
        assert_eq!(moved.unwrap().advertiser_id, second);

        // A tracker can follow, and loses the campaigns it leaves behind.
        let behind = office.campaign("Behind", json!({})).await;
        let path = format!("/campaigns/{behind}/trackers");
        let links = json!({ "view_window": 0, "click_window": 60, "links": [link(mine)] });
        client.put(&path, links).await.ok();
        let path = format!("/trackers/{mine}/advertiser");
        client.put(&path, json!({ "advertiser_id": 987_654 })).await.fails(404);
        client.put(&path, json!({ "advertiser_id": first })).await.ok();
        assert_eq!(campaign_tracker::Entity::find().count(&world.db).await.unwrap(), 1);
        client.put(&path, json!({ "advertiser_id": second })).await.ok();
        assert_eq!(campaign_tracker::Entity::find().count(&world.db).await.unwrap(), 0);
        let shown = client.get(&format!("/trackers/{mine}")).await.ok();
        assert_eq!(shown["advertiser_id"], second);
        office.server.stop(&world).await;
    });
}

#[test]
fn campaigns_are_linked_before_there_are_banners_that_fit() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let small = office.html_banner(campaign, (10, 10)).await;
        let zone = office.zone("Top", "banner", Some((468, 60))).await;
        let path = format!("/campaigns/{campaign}/zones");
        let offered = async || client.get(&path).await.ok()[0]["zones"][0].clone();
        let before = offered().await;
        assert_eq!((&before["linked"], &before["fits"]), (&json!(false), &json!(false)));
        client.put(&path, json!({ "link": [zone], "unlink": [] })).await.ok();
        assert!(links(&world).await.is_empty(), "the small banner stays out");
        let banner = office.html_banner(campaign, (468, 60)).await;
        assert_eq!(links(&world).await, [(banner, zone)], "banners that fit follow");
        let alone = client.get(&format!("/banners/{small}/zones")).await.ok();
        assert_eq!(alone, json!([]), "a banner is only offered zones it fits");

        let row = ad_stat::ActiveModel {
            interval_start: Set(chrono::Utc::now()),
            campaign_id: Set(campaign),
            banner_id: Set(banner),
            zone_id: Set(zone),
            impressions: Set(2000),
            clicks: Set(10),
            revenue: Set("5".parse().unwrap()),
            priced: Set(true),
            ..Default::default()
        };
        ad_stat::Entity::insert(row).exec_without_returning(&world.db).await.unwrap();
        let after = offered().await;
        assert_eq!((&after["linked"], &after["fits"]), (&json!(true), &json!(true)));
        assert_eq!((&after["impressions"], &after["ecpm"]), (&json!(2000), &json!(2.5)));
        office.server.stop(&world).await;
    });
}

#[test]
fn banners_that_browsers_block_are_pointed_out() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let create = async |more: Value| {
            let mut form = json!({
                "campaign_id": campaign, "name": "Banner", "weight": 1, "width": 468, "height": 60,
            });
            form.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            let answer = client.upload(Method::POST, "/banners", form, None).await;
            client.get(&format!("/banners/{}", id(answer.ok()))).await.ok()
        };
        for (url, is_insecure) in [("http://cdn.example/a", true), ("https://cdn.example/a", false)]
        {
            let image = create(json!({ "kind": "external_image", "image_url": url })).await;
            assert_eq!(image["is_insecure"], is_insecure, "{url}");
            let html = format!("<a href='http://shop.example'><img src='{url}'></a>");
            let html = create(json!({ "kind": "html", "html": html })).await;
            assert_eq!(html["is_insecure"], is_insecure, "{url}");
        }
        // Clicks may lead to a phone or an app, but not run anything in the page.
        for (url, is_fine) in
            [("tel:+4612345678", true), ("{landing}", true), ("javascript:alert(1)", false)]
        {
            let form = json!({
                "campaign_id": campaign, "kind": "text", "name": "Call", "weight": 1,
                "body": "Call us", "click_url": url,
            });
            let answer = client.upload(Method::POST, "/banners", form, None).await;
            if is_fine {
                answer.ok()
            } else {
                answer.fails(422)
            };
        }
        let listed = client.get(&format!("/banners?campaign_id={campaign}")).await.ok();
        let call = listed.as_array().unwrap().iter().find(|row| row["click_url"] == "{landing}");
        assert!(call.unwrap()["updated_at"].is_string(), "{listed}");
        office.server.stop(&world).await;
    });
}

#[test]
fn websites_and_zones_are_copied_moved_and_deleted() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let banner = office.html_banner(campaign, (468, 60)).await;
        let zone = office.zone("Top", "banner", Some((468, 60))).await;
        let small = office.zone("Small", "banner", Some((10, 10))).await;
        let change = |link: &[i64], unlink: &[i64]| json!({ "link": link, "unlink": unlink });
        let path = format!("/banners/{banner}/zones");
        client.put(&path, change(&[zone, small], &[])).await.fails(409);
        assert!(links(&world).await.is_empty(), "nothing is linked if one does not fit");
        client.put(&path, change(&[zone], &[])).await.ok();
        assert_eq!(client.get(&format!("/zones/{zone}/usage")).await.ok()["campaigns"], 1);

        let copy = id(client.post(&format!("/zones/{zone}/copies"), json!({})).await.ok());
        assert_eq!(links(&world).await, [(banner, zone), (banner, copy)]);
        client.put(&path, change(&[], &[copy])).await.ok();
        let by_zone = format!("/zones/{copy}/banners/{banner}");
        client.put(&by_zone, json!({})).await.ok();
        assert_eq!(links(&world).await, [(banner, zone), (banner, copy)]);
        client.delete(&by_zone).await.ok();
        assert_eq!(links(&world).await, [(banner, zone)]);

        let site = office.agency.website.id;
        let form = json!({
            "url": "https://new.example", "name": "New name", "contact": "Someone",
            "email": "someone@example.com", "comments": "",
        });
        client.put(&format!("/websites/{site}"), form.clone()).await.ok();
        let row = account::Entity::find_by_id(office.agency.website.account_id).one(&world.db);
        assert_eq!(row.await.unwrap().unwrap().name, "New name");
        let second = id(client.post(&format!("/websites/{site}/copies"), json!({})).await.ok());
        let shown = client.get("/websites").await.ok();
        let shown: Vec<_> =
            shown.as_array().unwrap().iter().map(|row| (&row["name"], &row["zones"])).collect();
        let expected = (json!("Copy of New name"), json!("New name"), json!(3));
        assert_eq!(shown, [(&expected.0, &expected.2), (&expected.1, &expected.2)]);
        assert_eq!(links(&world).await.len(), 1, "a copied website starts without ads");

        let other = world.agency().await;
        let target = format!("/zones/{zone}/website");
        client.put(&target, json!({ "website_id": other.website.id })).await.fails(404);
        client.put(&target, json!({ "website_id": second })).await.ok();
        client.delete(&format!("/websites/{}", other.website.id)).await.fails(404);
        client.delete(&format!("/websites/{site}")).await.ok();
        assert_eq!(zone::Entity::find().count(&world.db).await.unwrap(), 4);
        assert_eq!(links(&world).await, [(banner, zone)], "the moved zone keeps its ads");
        client.delete(&format!("/websites/{second}")).await.ok();
        assert!(links(&world).await.is_empty());
        office.server.stop(&world).await;
    });
}

#[test]
fn banners_are_copied_and_moved_with_the_right_zones() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let (first, second) =
            (office.campaign("First", json!({})).await, office.campaign("Second", json!({})).await);
        let left = office.zone("Left", "banner", Some((468, 60))).await;
        let right = office.zone("Right", "banner", Some((468, 60))).await;
        for (campaign, zone) in [(first, left), (second, right)] {
            let change = json!({ "link": [zone], "unlink": [] });
            client.put(&format!("/campaigns/{campaign}/zones"), change).await.ok();
        }
        let banner = office.html_banner(first, (468, 60)).await;
        let copy = id(client.post(&format!("/banners/{banner}/copies"), json!({})).await.ok());
        assert_eq!(links(&world).await, [(banner, left), (copy, left)]);

        let target = json!({ "campaign_id": second });
        client.put(&format!("/banners/{copy}/campaign"), target.clone()).await.ok();
        assert_eq!(links(&world).await, [(banner, left), (copy, right)]);
        client.put(&format!("/banners/{copy}/campaign"), target).await.ok();
        assert_eq!(links(&world).await, [(banner, left), (copy, right)], "nothing to move");
        let other = world.agency().await;
        let theirs = world.campaign(&other, 0).await;
        let target = json!({ "campaign_id": theirs.id });
        client.put(&format!("/banners/{copy}/campaign"), target).await.fails(404);

        let code = json!({ "prepend": "<i>", "append": "</i>" });
        client.put(&format!("/banners/{copy}/advanced"), code).await.ok();
        let row = banner::Entity::find_by_id(copy).one(&world.db).await.unwrap().unwrap();
        assert_eq!((row.prepend.as_str(), row.append.as_str()), ("<i>", "</i>"));

        let copied = id(client.post(&format!("/campaigns/{second}/copies"), json!({})).await.ok());
        let rows = banner::Entity::find().all(&world.db).await.unwrap();
        let new = rows.iter().find(|row| row.campaign_id == copied).unwrap().id;
        assert_eq!(links(&world).await, [(banner, left), (copy, right), (new, right)]);
        office.server.stop(&world).await;
    });
}

#[test]
fn websites_and_advertisers_only_do_what_they_may() {
    run(async |world: World| {
        let office = office(&world).await;
        let secret = office.campaign("Top secret", json!({ "anonymous": true })).await;
        let banner = office.html_banner(secret, (468, 60)).await;
        let zone = office.zone("Zone", "banner", Some((468, 60))).await;
        let website = office.agency.website.account_id;
        world.user(website, "viewer", &[]).await;
        world
            .user(
                website,
                "editor",
                &[
                    Permission::ZoneEdit,
                    Permission::ZoneLink,
                    Permission::ZoneAdd,
                    Permission::UserLogAccess,
                ],
            )
            .await;
        let buyer = office.agency.advertiser.account_id;
        world.user(buyer, "buyer", &[Permission::BannerEdit, Permission::BannerDeactivate]).await;

        let viewer = Client::login(&office.server, "viewer").await;
        let path = format!("/zones/{zone}");
        viewer.get(&path).await.ok();
        assert_eq!(viewer.get("/zones").await.ok().as_array().unwrap().len(), 1);
        let form = json!({
            "name": "Mine", "description": "", "kind": "banner", "width": 468, "height": 60,
            "comments": "",
        });
        viewer.put(&path, form.clone()).await.fails(403);
        viewer.get(&format!("{path}/links")).await.fails(403);
        viewer.post(&format!("{path}/copies"), json!({})).await.fails(403);
        viewer.delete(&path).await.fails(403);

        let editor = Client::login(&office.server, "editor").await;
        editor.put(&path, form).await.ok();
        editor.delete(&path).await.fails(403);
        editor.get(&format!("/campaigns/{secret}")).await.fails(404);
        editor.get(&format!("/campaigns/{secret}/zones")).await.fails(403);
        let candidates = editor.get(&format!("{path}/candidates")).await.ok();
        assert_eq!(candidates[0]["name"], format!("Hidden campaign {secret}"));
        assert!(!candidates.to_string().contains("secret"), "{candidates}");
        editor.put(&format!("{path}/campaigns/{secret}"), json!({})).await.ok();
        assert_eq!(links(&world).await, [(banner, zone)]);
        editor.delete(&format!("{path}/banners/{banner}")).await.ok();
        editor.put(&format!("{path}/banners/{banner}"), json!({})).await.ok();
        let log = editor.get("/audit").await.ok();
        assert_eq!(log["total"], 5, "the zone itself has been edited too: {log}");
        assert_eq!(log["rows"][0]["name"], format!("Hidden banner {banner}"));
        assert_eq!(log["rows"][2]["name"], format!("Hidden campaign {secret}"));
        assert!(!log.to_string().contains("secret"), "{log}");

        // Neither does an error tell who else is in the newsletter.
        let newsletter = office.zone("Newsletter", "email", Some((468, 60))).await;
        for name in ["Other secret", "Open"] {
            let dates = json!({
                "starts_on": "2030-05-01", "ends_on": "2030-05-31", "anonymous": name != "Open",
            });
            let campaign = office.campaign(name, dates).await;
            let path = format!("/zones/{newsletter}/campaigns/{campaign}");
            let answer = editor.put(&path, json!({})).await;
            if name == "Open" {
                let problem = answer.fails(409);
                assert!(problem["message"].as_str().unwrap().contains("Hidden campaign"));
                assert!(!problem.to_string().contains("secret"), "{problem}");
            } else {
                answer.ok();
            }
        }

        let chance = editor.get(&format!("{path}/probabilities")).await.ok();
        assert!(!chance.to_string().contains("secret"), "{chance}");
        editor.delete(&format!("{path}/campaigns/{secret}")).await.ok();
        assert!(links(&world).await.is_empty());

        // Campaigns and zones of other managers are out of reach.
        let other = world.agency().await;
        let theirs = world.campaign(&other, 0).await;
        let their_zone = world.zone(&other).await;
        editor.put(&format!("{path}/campaigns/{}", theirs.id), json!({})).await.fails(404);
        let change = json!({ "link": [their_zone.id], "unlink": [] });
        office.client.put(&format!("/campaigns/{secret}/zones"), change.clone()).await.fails(404);
        office.client.put(&format!("/banners/{banner}/zones"), change).await.fails(404);
        let chain = json!({
            "chain_zone_id": their_zone.id, "total_cap": 0, "session_cap": 0, "block_seconds": 0,
            "show_capped_without_cookie": false, "prepend": "", "append": "",
            "append_always": false,
        });
        office.client.put(&format!("{path}/advanced"), chain).await.fails(422);

        let buyer = Client::login(&office.server, "buyer").await;
        let path = format!("/banners/{banner}");
        let form = json!({ "name": "New name", "weight": 99, "html": "x", "comments": "mine" });
        buyer.upload(Method::PUT, &path, form, None).await.ok();
        let row = banner::Entity::find_by_id(banner).one(&world.db).await.unwrap().unwrap();
        assert_eq!((row.name.as_str(), row.weight), ("New name", 1), "weight is for managers");
        assert!(row.comments.is_empty());
        buyer.get(&format!("{path}/rules")).await.fails(403);
        buyer.delete(&path).await.fails(403);
        buyer.put("/banners/status", json!({ "ids": [banner], "active": false })).await.ok();
        buyer.put("/banners/status", json!({ "ids": [banner], "active": true })).await.fails(403);
        let seen = buyer.get(&format!("/campaigns/{secret}")).await.ok();
        assert_eq!(seen["comments"], "", "notes of the manager stay there");
        assert_eq!(buyer.get("/zones").await.status, 403);
        office.server.stop(&world).await;
    });
}

#[test]
fn chained_zones_fit_and_vanish_with_their_zone() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let first = office.zone("First", "banner", Some((468, 60))).await;
        let same = office.zone("Same size", "banner", Some((468, 60))).await;
        let any = office.zone("Any size", "banner", None).await;
        office.zone("Other size", "banner", Some((1, 1))).await;
        office.zone("Other kind", "text", None).await;
        let chains = client.get(&format!("/zones/{first}/chains")).await.ok();
        let names: Vec<_> = chains.as_array().unwrap().iter().map(|zone| &zone["id"]).collect();
        assert_eq!(names, [any, same]);
        let form = json!({
            "chain_zone_id": same, "total_cap": 1, "session_cap": 2, "block_seconds": 3,
            "show_capped_without_cookie": true, "prepend": "<i>", "append": "</i>",
            "append_always": true,
        });
        client.put(&format!("/zones/{first}/advanced"), form).await.ok();
        let copy = id(client.post(&format!("/zones/{first}/copies"), json!({})).await.ok());
        let copy = client.get(&format!("/zones/{copy}")).await.ok();
        assert_eq!(
            (&copy["advanced"]["chain_zone_id"], &copy["advanced"]["append"]),
            (&json!(same), &json!("</i>"))
        );
        // A chain ends if the sizes no longer fit, at either end.
        let resize = async |zone: i64, width: i32| {
            let form = json!({
                "name": "Zone", "description": "", "kind": "banner", "width": width,
                "height": 60, "comments": "",
            });
            client.put(&format!("/zones/{zone}"), form).await.ok();
        };
        let chain = async |zone: i64| {
            let row = zone::Entity::find_by_id(zone).one(&world.db).await.unwrap();
            row.unwrap().chain_zone_id
        };
        let copied = id(copy.clone());
        resize(copied, 728).await;
        assert_eq!((chain(first).await, chain(copied).await), (Some(same), None));
        resize(same, 728).await;
        assert_eq!(chain(first).await, None);
        let mut form = client.get(&format!("/zones/{copied}")).await.ok()["advanced"].clone();
        form["chain_zone_id"] = json!(same);
        client.put(&format!("/zones/{copied}/advanced"), form).await.ok();
        client.delete(&format!("/zones/{same}")).await.ok();
        assert_eq!(chain(copied).await, None);

        // A zone that becomes an email zone keeps nothing that only works on pages.
        let form = json!({
            "name": "First", "description": "", "kind": "email", "width": 468, "height": 60,
            "comments": "",
        });
        client.put(&format!("/zones/{first}"), form).await.ok();
        let row = zone::Entity::find_by_id(first).one(&world.db).await.unwrap().unwrap();
        assert_eq!(
            (row.kind, row.append.as_str(), row.append_always),
            (ZoneKind::Email, "", false)
        );
        office.server.stop(&world).await;
    });
}

#[test]
fn settings_decide_what_can_be_added() {
    run(async |world: World| {
        let office = office(&world).await;
        let admin = world.account(reoxide_entity::enums::AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let before = office.campaign("Before", json!({})).await;
        office.html_banner(before, (468, 60)).await;
        let zone = office.zone("Top", "banner", Some((468, 60))).await;
        let tag = async |kind: &str| office.client.get(&format!("/zones/{zone}/tags/{kind}")).await;
        tag("popup").await.ok();
        let change = json!({
            "banners": { "disabled_kinds": ["html"], "disabled_tags": ["popup"] },
            "logging": { "view_window": 3600, "click_window": 86_400 },
        });
        root.put("/settings", change).await.ok();

        let after = office.campaign("After", json!({})).await;
        let windows = async |id: i64| {
            let row = reoxide_entity::campaign::Entity::find_by_id(id).one(&world.db).await;
            let row = row.unwrap().unwrap();
            (row.view_window, row.click_window)
        };
        assert_eq!(windows(before).await, (0, 0), "campaigns that exist keep theirs");
        assert_eq!(windows(after).await, (3600, 86_400));

        let form = json!({
            "campaign_id": after, "kind": "html", "name": "Banner", "weight": 1,
            "html": "<b>Buy!</b>", "width": 468, "height": 60,
        });
        let problem = office.client.upload(Method::POST, "/banners", form, None).await.fails(422);
        assert_eq!(problem["fields"]["kind"], "This type of banner is not allowed");
        let shown = office.client.get("/session").await.ok();
        assert_eq!(shown["features"]["disabled_banner_kinds"], json!(["html"]));
        assert_eq!(shown["features"]["disabled_tags"], json!(["popup"]));
        tag("popup").await.fails(409);
        tag("async").await.ok();

        let website = office.agency.website.id;
        let all_zones =
            async |kind: &str| office.client.get(&format!("/websites/{website}/tags/{kind}")).await;
        all_zones("async").await.ok();
        root.put("/settings", json!({ "banners": { "disabled_tags": ["async"] } })).await.ok();
        all_zones("async").await.fails(409);
        all_zones("page").await.ok();

        let all =
            ["image", "external_image", "html", "html5", "text", "video_inline", "video_overlay"];
        root.put("/settings", json!({ "banners": { "disabled_kinds": all } })).await.fails(422);
        root.put("/settings", json!({ "logging": { "view_window": -1 } })).await.fails(422);
        office.server.stop(&world).await;
    });
}

#[test]
fn email_zones_show_one_banner_of_a_campaign() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let zone = office.zone("Newsletter", "email", Some((468, 60))).await;
        let other = office.zone("Front page", "banner", Some((468, 60))).await;
        let may = json!({ "starts_on": "2030-05-01", "ends_on": "2030-05-31" });
        let may = office.campaign("May", may).await;
        let picture = async |size: (i32, i32)| {
            let form = json!({
                "campaign_id": may, "kind": "external_image", "name": "Picture", "weight": 1,
                "image_url": "https://cdn.example/ad.png", "click_url": "https://shop.example",
                "width": size.0, "height": size.1,
            });
            id(client.upload(Method::POST, "/banners", form, None).await.ok())
        };
        let first = picture((468, 60)).await;
        let path = format!("/campaigns/{may}/zones");
        let both = json!({ "link": [zone, other], "unlink": [] });
        client.put(&path, both.clone()).await.ok();

        // Nobody could tell which of two a reader has clicked, so the others stay out of it.
        let second = picture((468, 60)).await;
        assert_eq!(links(&world).await, [(first, zone), (first, other), (second, other)]);
        // Nor do they come in when the zone changes.
        let shape = |width: i32, height: i32| {
            json!({
                "name": "Newsletter", "description": "", "kind": "email", "width": width,
                "height": height, "comments": "",
            })
        };
        let mut form = client.get(&format!("/zones/{zone}")).await.ok();
        for size in [(300, 250), (468, 60)] {
            form.as_object_mut()
                .unwrap()
                .extend(shape(size.0, size.1).as_object().unwrap().clone());
            client.put(&format!("/zones/{zone}"), form.clone()).await.ok();
        }
        assert_eq!(links(&world).await, [(first, zone), (first, other), (second, other)]);
        let copy = id(client.post(&format!("/banners/{first}/copies"), json!({})).await.ok());
        let expected = [(first, zone), (first, other), (second, other), (copy, other)];
        assert_eq!(links(&world).await, expected);
        let resized = picture((300, 250)).await;
        let form = json!({
            "name": "Picture", "weight": 1, "image_url": "https://cdn.example/ad.png",
            "click_url": "https://shop.example", "width": 468, "height": 60,
        });
        client.upload(Method::PUT, &format!("/banners/{resized}"), form, None).await.ok();
        assert!(!links(&world).await.contains(&(resized, zone)));
        client.put(&format!("/zones/{zone}/banners/{second}"), json!({})).await.fails(409);

        // Another one can take its place.
        client.delete(&format!("/zones/{zone}/banners/{first}")).await.ok();
        client.put(&format!("/zones/{zone}/banners/{second}"), json!({})).await.ok();
        assert!(links(&world).await.contains(&(second, zone)));
        client.put(&path, json!({ "link": [], "unlink": [zone] })).await.ok();
        client.put(&path, both).await.fails(409);
        office.server.stop(&world).await;
    });
}

#[test]
fn a_campaign_in_an_email_zone_can_be_copied() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let email = office.zone("Newsletter", "email", Some((468, 60))).await;
        let zone = office.zone("Front page", "banner", Some((468, 60))).await;
        let may = json!({ "starts_on": "2030-05-01", "ends_on": "2030-05-31" });
        let may = office.campaign("May", may).await;
        let form = json!({
            "campaign_id": may, "kind": "external_image", "name": "Picture", "weight": 1,
            "image_url": "https://cdn.example/ad.png", "width": 468, "height": 60,
        });
        let banner = id(client.upload(Method::POST, "/banners", form, None).await.ok());
        let change = json!({ "link": [email, zone], "unlink": [] });
        client.put(&format!("/campaigns/{may}/zones"), change).await.ok();

        // Both run at the same time, so the copy cannot be in the same email.
        let copy = id(client.post(&format!("/campaigns/{may}/copies"), json!({})).await.ok());
        let rows = banner::Entity::find().all(&world.db).await.unwrap();
        let new = rows.iter().find(|row| row.campaign_id == copy).unwrap().id;
        assert_eq!(links(&world).await, [(banner, email), (banner, zone), (new, zone)]);
        let rows = campaign_zone::Entity::find().all(&world.db).await.unwrap();
        let of_copy: Vec<_> = rows.iter().filter(|row| row.campaign_id == copy).collect();
        assert_eq!(of_copy.iter().map(|row| row.zone_id).collect::<Vec<_>>(), [zone]);
        office.server.stop(&world).await;
    });
}

#[test]
fn changed_rule_sets_lead_to_new_priorities() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let office = office(&world).await;
        let client = &office.client;
        let zone = office.zone("Front page", "banner", Some((468, 60))).await;
        let contract = json!({
            "priority": 5, "weight": 0,
            "daily_target": { "action": "impressions", "count": 240 },
        });
        let campaign = office.campaign("Contract", contract).await;
        let banner = office.html_banner(campaign, (468, 60)).await;
        client.put(&format!("/zones/{zone}/banners/{banner}"), json!({})).await.ok();
        let set = json!({ "website_id": null, "name": "Set", "description": "", "comments": "" });
        let set = id(client.post("/rule-sets", set).await.ok());
        let form = json!({
            "rules": [{ "logical": "and", "type": "rule_set", "op": "any_of", "ids": [set] }],
            "total_cap": 0, "session_cap": 0, "block_seconds": 0,
        });
        client.put(&format!("/banners/{banner}/rules"), form).await.ok();
        // A priority that is not zero is the work of the last calculation.
        let forget = async || {
            let link = banner_zone::Entity::find_by_id((banner, zone)).one(&world.db).await;
            let mut link = link.unwrap().unwrap().into_active_model();
            link.priority = Set(0.0);
            link.update(&world.db).await.unwrap();
        };
        let is_calculated = async || {
            eventually(async || {
                let link = banner_zone::Entity::find_by_id((banner, zone)).one(&world.db).await;
                (link.unwrap().unwrap().priority > 0.0).then_some(())
            })
            .await;
        };
        is_calculated().await;
        forget().await;
        let rule = json!({ "logical": "and", "type": "source", "op": "is", "value": "x" });
        client.put(&format!("/rule-sets/{set}/rules"), json!({ "rules": [rule] })).await.ok();
        is_calculated().await;
        forget().await;
        client.delete(&format!("/rule-sets/{set}")).await.ok();
        is_calculated().await;
        office.server.stop(&world).await;
    });
}

#[test]
fn companions_are_other_banners_of_a_remnant_campaign() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Video", json!({})).await;
        let other = office.campaign("Other", json!({})).await;
        let own = office.html_banner(campaign, (300, 250)).await;
        let foreign = office.html_banner(other, (300, 250)).await;
        let form = |companion: i64| {
            json!({
                "campaign_id": campaign, "kind": "video_inline", "name": "Video", "weight": 1,
                "video": {
                    "source": "url", "file_url": "https://cdn.example/a.mp4",
                    "media_type": "video/mp4", "duration_seconds": 10, "companion_id": companion,
                },
            })
        };
        let post = async |companion: i64| {
            client.upload(Method::POST, "/banners", form(companion), None).await
        };
        let video = id(post(own).await.ok());
        let refused = json!({ "video.companion": "This companion banner cannot be used" });
        for companion in [foreign, video, 0] {
            assert_eq!(post(companion).await.fails(422)["fields"], refused, "{companion}");
        }
        let row = campaign::Entity::find_by_id(campaign).one(&world.db).await.unwrap().unwrap();
        let mut row = row.into_active_model();
        row.priority = Set(5);
        row.update(&world.db).await.unwrap();
        assert_eq!(post(own).await.fails(422)["fields"], refused, "contracts have none");
        office.server.stop(&world).await;
    });
}

#[test]
fn files_decide_the_size_unless_one_is_given() {
    run(async |world: World| {
        let bucket = world.bucket().await;
        let office = office_with(&world, |options| bucket.use_it(options)).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let form = |kind: &str, size: (i32, i32)| {
            json!({
                "campaign_id": campaign, "kind": kind, "name": kind, "weight": 1,
                "width": size.0, "height": size.1,
            })
        };
        let post = async |form: Value, file: &[u8]| {
            client.upload(Method::POST, "/banners", form, Some(file)).await
        };
        let sized = id(post(form("image", (300, 250)), GIF).await.ok());
        let shown = client.get(&format!("/banners/{sized}")).await.ok();
        assert_eq!((&shown["form"]["width"], &shown["form"]["height"]), (&json!(300), &json!(250)));

        let half = id(post(form("image", (300, 0)), GIF).await.ok());
        let shown_half = client.get(&format!("/banners/{half}")).await.ok();
        let size = (&shown_half["form"]["width"], &shown_half["form"]["height"]);
        assert_eq!(size, (&json!(3), &json!(2)), "half a size is no size");

        let drawing = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
        let problem = post(form("image", (0, 0)), drawing).await.fails(422);
        let message =
            "The size of the image could not be detected. Enter its width and height in pixels.";
        assert_eq!(problem["fields"], json!({ "file": message }));
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("index.html", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"<html><body>Hi</body></html>").unwrap();
        let without_size = zip.finish().unwrap().into_inner();
        let problem = post(form("html5", (0, 0)), &without_size).await.fails(422);
        let message = "The banner size could not be detected. Enter its width and height in \
                       pixels and select the ZIP file again.";
        assert_eq!(problem["fields"], json!({ "file": message }));

        // A new file takes the place of the old one.
        let path = format!("/banners/{sized}");
        let before = shown["file_url"].as_str().unwrap().to_owned();
        let dot = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff;";
        let changed = client.upload(Method::PUT, &path, shown["form"].clone(), Some(dot)).await;
        let changed = changed.ok();
        assert_ne!(changed["file_url"], before.as_str());
        assert_eq!(
            reqwest::get(changed["file_url"].as_str().unwrap())
                .await
                .unwrap()
                .bytes()
                .await
                .unwrap(),
            dot.as_slice()
        );
        assert_eq!(
            (&changed["form"]["width"], &changed["form"]["height"]),
            (&json!(300), &json!(250))
        );
        office.server.stop(&world).await;
    });
}

#[test]
fn overlays_keep_only_what_they_show() {
    run(async |world: World| {
        let bucket = world.bucket().await;
        let office = office_with(&world, |options| bucket.use_it(options)).await;
        let client = &office.client;
        let campaign = office.campaign("Video", json!({})).await;
        let video = |source: &str, overlay: Value| {
            json!({
                "campaign_id": campaign, "kind": "video_overlay", "name": "Overlay", "weight": 1,
                "html": "<b>Buy!</b>",
                "video": {
                    "source": source, "file_url": "https://cdn.example/a.mp4",
                    "media_type": "video/mp4", "duration_seconds": 10, "overlay": overlay,
                },
            })
        };
        let image = video("url", json!({ "format": "image" }));
        let banner = id(client.upload(Method::POST, "/banners", image, Some(GIF)).await.ok());
        let row =
            async || banner::Entity::find_by_id(banner).one(&world.db).await.unwrap().unwrap();
        let file = row().await.file;
        assert!(file.ends_with(".gif"), "{file}");
        let path = format!("/banners/{banner}");
        let image = video("url", json!({ "format": "image" }));
        client.upload(Method::PUT, &path, image, None).await.ok();
        assert_eq!(row().await.file, file, "it still shows the image");
        let html = video("url", json!({ "format": "html" }));
        client.upload(Method::PUT, &path, html, None).await.ok();
        assert_eq!(row().await.file, "", "the image is no longer shown");

        // Above the publisher's own video, only the overlay is left.
        let html = video("none", json!({ "format": "html" }));
        client.upload(Method::PUT, &path, html, None).await.ok();
        let stored = row().await.video.unwrap();
        assert_eq!((&stored["source"], &stored["file_url"]), (&json!("none"), &json!("")));
        office.server.stop(&world).await;
    });
}

#[test]
fn banners_are_listed_with_their_caps_and_paused_together() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let mut banners = Vec::new();
        for (total, session, block) in [(0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1)] {
            let banner = office.html_banner(campaign, (468, 60)).await;
            let row = banner::Entity::find_by_id(banner).one(&world.db).await.unwrap();
            let mut row = row.unwrap().into_active_model();
            row.total_cap = Set(total);
            row.session_cap = Set(session);
            row.block_seconds = Set(block);
            row.update(&world.db).await.unwrap();
            banners.push(banner);
        }
        let listed = client.get(&format!("/banners?campaign_id={campaign}")).await.ok();
        let caps: Vec<_> = listed.as_array().unwrap().iter().map(|row| &row["has_caps"]).collect();
        assert_eq!(caps, [&json!(false), &json!(true), &json!(true), &json!(true)]);

        let pause = json!({ "ids": [banners[0], banners[1]], "active": false });
        let answer = client.put("/banners/status", pause).await;
        assert_eq!(answer.status, 204);
        let rows = banner::Entity::find().order_by_asc(banner::Column::Id).all(&world.db).await;
        let statuses: Vec<_> = rows.unwrap().iter().map(|row| (row.id, row.status)).collect();
        let (paused, running) = (BannerStatus::Paused, BannerStatus::Running);
        let expected = [
            (banners[0], paused),
            (banners[1], paused),
            (banners[2], running),
            (banners[3], running),
        ];
        assert_eq!(statuses, expected);
        let resume = json!({ "ids": [banners[1]], "active": true });
        assert_eq!(client.put("/banners/status", resume).await.status, 204);
        let row = banner::Entity::find_by_id(banners[1]).one(&world.db).await.unwrap();
        assert_eq!(row.unwrap().status, running);
        office.server.stop(&world).await;
    });
}

#[test]
fn forms_with_files_that_are_broken_or_too_large_are_refused() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let url = format!("{}/api/banners", office.server.url);
        let form = json!({
            "campaign_id": campaign, "kind": "html", "name": "Banner", "weight": 1,
            "html": "<b>Buy!</b>", "width": 468, "height": 60,
        });
        let multipart = |parts: Vec<Vec<u8>>| {
            let parts = futures_util::stream::iter(parts.into_iter().map(Ok::<_, std::io::Error>));
            let request = client.http.post(&url).body(reqwest::Body::wrap_stream(parts));
            request.header("content-type", "multipart/form-data; boundary=edge")
        };
        let part = |name: &str| {
            format!("--edge\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                .into_bytes()
        };
        let end = b"\r\n--edge--\r\n".to_vec();

        // Parts that nobody asked for are left out.
        let extra = [part("note"), b"hello".to_vec(), b"\r\n".to_vec(), part("form")];
        let body = [extra.as_slice(), &[form.to_string().into_bytes(), end.clone()]].concat();
        client.send(multipart(body)).await.ok();
        let cut_off = vec![part("form"), b"{\"campaign_id\"".to_vec()];
        let problem = client.send(multipart(cut_off)).await.fails(400);
        assert_eq!(problem["message"], "field \"form\" received with incomplete data");

        // More than a video and an image together, and the room around them. The server refuses
        // while 16 megabytes are still on their way, and the sender still gets the answer.
        let megabyte = vec![b'x'; 1024 * 1024];
        let mut large = vec![part("note")];
        large.extend(std::iter::repeat_n(megabyte, 137));
        large.push(end);
        let problem = client.send(multipart(large)).await.fails(422);
        assert_eq!(problem["fields"], json!({ "file": "The file exceeds the allowed size" }));
        office.server.stop(&world).await;
    });
}

#[test]
fn zones_are_listed_and_chained_where_they_fit() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let agency = &office.agency;
        let banner = office.zone("Banner", "banner", Some((468, 60))).await;
        let any = office.zone("Any size", "banner", None).await;
        let tall = office.zone("Tall", "banner", Some((468, 600))).await;
        let layer = office.zone("Layer", "interstitial", Some((1, 1))).await;
        let other_layer = office.zone("Other layer", "interstitial", Some((300, 250))).await;
        let mail = office.zone("Mail", "email", Some((468, 60))).await;
        office.zone("Other mail", "email", Some((468, 60))).await;
        let website = json!({
            "name": "Second", "url": "https://second.example", "contact": "Wendy",
            "email": "w@example.com", "comments": "",
        });
        let second = id(client.post("/websites", website).await.ok());
        let form = json!({
            "website_id": second, "name": "Elsewhere", "description": "", "kind": "banner",
            "width": 468, "height": 60, "comments": "",
        });
        let elsewhere = id(client.post("/zones", form).await.ok());
        let ids = |zones: Value| {
            let zones = zones.as_array().unwrap().iter();
            zones.map(|zone| zone["id"].as_i64().unwrap()).collect::<Vec<_>>()
        };
        let mut all = ids(client.get("/zones").await.ok());
        all.sort_unstable();
        assert_eq!(all, [banner, any, tall, layer, other_layer, mail, mail + 1, elsewhere]);
        let path = format!("/zones?website_id={second}");
        assert_eq!(ids(client.get(&path).await.ok()), [elsewhere]);
        let other = world.agency().await;
        let path = format!("/zones?website_id={}", other.website.id);
        assert_eq!(client.get(&path).await.ok(), json!([]));
        world.user(agency.advertiser.account_id, "buyer", &[]).await;
        Client::login(&office.server, "buyer").await.get("/zones").await.fails(403);

        let chains = async |client: &Client, zone: i64| {
            ids(client.get(&format!("/zones/{zone}/chains")).await.ok())
        };
        assert_eq!(chains(client, any).await, [banner, elsewhere, tall]);
        assert_eq!(chains(client, banner).await, [any, elsewhere]);
        assert_eq!(chains(client, layer).await, [other_layer], "of any size");
        assert_eq!(chains(client, mail).await, Vec::<i64>::new());
        world.user(agency.website.account_id, "paper", &[Permission::ZoneEdit]).await;
        let paper = Client::login(&office.server, "paper").await;
        assert_eq!(chains(&paper, banner).await, [any], "only zones of the website itself");

        let advanced = |chain: i64| {
            json!({
                "chain_zone_id": chain, "total_cap": 0, "session_cap": 0, "block_seconds": 0,
                "show_capped_without_cookie": false, "prepend": "<i>", "append": "</i>",
                "append_always": false,
            })
        };
        let change = async |client: &Client, zone: i64, chain: i64| {
            client.put(&format!("/zones/{zone}/advanced"), advanced(chain)).await
        };
        let problem = change(client, banner, tall).await.fails(422);
        assert_eq!(problem["fields"], json!({ "chain_zone_id": "This zone cannot be used" }));
        change(client, layer, other_layer).await.ok();
        let row =
            async |zone: i64| zone::Entity::find_by_id(zone).one(&world.db).await.unwrap().unwrap();
        let chained = row(layer).await;
        assert_eq!((chained.chain_zone_id, chained.prepend.as_str()), (Some(other_layer), ""));
        change(client, mail, banner).await.ok();
        assert_eq!(row(mail).await.chain_zone_id, None, "mail has no chains");
        // A website keeps the chain its manager has set to another website.
        change(client, banner, elsewhere).await.ok();
        change(&paper, banner, elsewhere).await.ok();
        assert_eq!(row(banner).await.chain_zone_id, Some(elsewhere));
        // The size of a layer does not matter.
        let form = json!({
            "name": "Layer", "description": "", "kind": "interstitial", "width": 2, "height": 2,
            "comments": "",
        });
        client.put(&format!("/zones/{layer}"), form).await.ok();
        assert_eq!(row(layer).await.chain_zone_id, Some(other_layer));
        office.server.stop(&world).await;
    });
}

#[test]
fn copied_zones_keep_the_campaigns_linked_to_them() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let zone = office.zone("Top", "banner", Some((468, 60))).await;
        client.put(&format!("/zones/{zone}/campaigns/{campaign}"), json!({})).await.ok();
        let copy = id(client.post(&format!("/zones/{zone}/copies"), json!({})).await.ok());
        let links = campaign_zone::Entity::find().all(&world.db).await.unwrap();
        let mut links: Vec<_> = links.iter().map(|link| (link.campaign_id, link.zone_id)).collect();
        links.sort_unstable();
        assert_eq!(links, [(campaign, zone), (campaign, copy)]);
        office.server.stop(&world).await;
    });
}

/// A banner as the database has it, changed by hand.
async fn reshaped(world: &World, id: i64, kind: BannerKind, size: (i32, i32)) -> banner::Model {
    let row = banner::Entity::find_by_id(id).one(&world.db).await.unwrap().unwrap();
    let mut row = row.into_active_model();
    row.kind = Set(kind);
    (row.width, row.height) = (Set(size.0), Set(size.1));
    row.update(&world.db).await.unwrap()
}

#[test]
fn campaigns_bring_the_banners_that_fit_each_zone() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let campaign = office.campaign("Summer", json!({})).await;
        let inline = office.html_banner(campaign, (468, 60)).await;
        reshaped(&world, inline, BannerKind::VideoInline, (0, 0)).await;
        let any = office.html_banner(campaign, (468, 60)).await;
        reshaped(&world, any, BannerKind::Html, (0, 0)).await;
        let flat = office.html_banner(campaign, (468, 60)).await;
        reshaped(&world, flat, BannerKind::Html, (0, 60)).await;
        let player = office.zone("Player", "video_inline", None).await;
        let overlay = office.zone("Overlay", "video_overlay", None).await;
        let top = office.zone("Top", "banner", Some((300, 250))).await;
        let change = json!({ "link": [player, overlay, top], "unlink": [] });
        client.put(&format!("/campaigns/{campaign}/zones"), change).await.ok();
        assert_eq!(links(&world).await, [(inline, player), (any, top)]);

        // What is linked by hand stays in sight, whether it fits or not.
        world
            .link(
                &banner::Entity::find_by_id(flat).one(&world.db).await.unwrap().unwrap(),
                &zone::Entity::find_by_id(top).one(&world.db).await.unwrap().unwrap(),
            )
            .await;
        let shown = client.get(&format!("/zones/{top}/links")).await.ok().to_string();
        assert!(shown.contains(&format!("\"id\":{flat}")), "{shown}");
        let zones = client.get(&format!("/banners/{flat}/zones")).await.ok().to_string();
        assert!(zones.contains(&format!("\"id\":{top}")), "{zones}");

        // A zone that becomes a layer keeps what still fits.
        let form = json!({
            "name": "Top", "description": "", "kind": "interstitial", "width": 300,
            "height": 250, "comments": "",
        });
        client.put(&format!("/zones/{top}"), form).await.ok();
        assert_eq!(links(&world).await, [(inline, player), (any, top)]);
        office.server.stop(&world).await;
    });
}

#[test]
fn email_zones_take_campaigns_one_after_the_other() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let zone = office.zone("Newsletter", "email", Some((468, 60))).await;
        let june = json!({ "starts_on": "2030-06-01", "ends_on": "2030-06-30" });
        let june = office.campaign("June", june).await;
        let may = json!({ "starts_on": "2030-05-01", "ends_on": "2030-05-31" });
        let may = office.campaign("May", may).await;
        for campaign in [june, may] {
            let change = json!({ "link": [zone], "unlink": [] });
            client.put(&format!("/campaigns/{campaign}/zones"), change).await.ok();
        }
        // The first picture of a campaign goes in, as nothing else of it is there.
        let form = json!({
            "campaign_id": may, "kind": "external_image", "name": "Picture", "weight": 1,
            "image_url": "https://cdn.example/ad.png", "width": 468, "height": 60,
        });
        let picture = id(client.upload(Method::POST, "/banners", form, None).await.ok());
        assert_eq!(links(&world).await, [(picture, zone)]);

        // A banner zone that changes its size takes the banners of its campaigns that fit then.
        let top = office.zone("Top", "banner", Some((300, 250))).await;
        let change = json!({ "link": [top], "unlink": [] });
        client.put(&format!("/campaigns/{may}/zones"), change).await.ok();
        let form = json!({
            "name": "Top", "description": "", "kind": "banner", "width": 468, "height": 60,
            "comments": "",
        });
        client.put(&format!("/zones/{top}"), form).await.ok();
        assert_eq!(links(&world).await, [(picture, zone), (picture, top)]);
        office.server.stop(&world).await;
    });
}

#[test]
fn rule_sets_are_listed_by_website_and_leave_banners_that_use_others() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let website = office.agency.website.id;
        let set = async |website: Value, name: &str| {
            let form = json!({
                "website_id": website, "name": name, "description": "", "comments": "",
            });
            id(client.post("/rule-sets", form).await.ok())
        };
        let nordic = set(json!(null), "Nordic").await;
        let readers = set(json!(website), "Readers").await;
        let listed = client.get(&format!("/rule-sets?website_id={website}")).await.ok();
        assert_eq!(listed.as_array().unwrap().len(), 1);
        assert_eq!((&listed[0]["id"], &listed[0]["website"]), (&json!(readers), &json!("Website")));
        let shown = client.get(&format!("/rule-sets/{readers}")).await.ok();
        assert_eq!(shown["website"], "Website");

        let rule = json!({ "logical": "and", "type": "source", "op": "is", "value": "x" });
        let path = format!("/rule-sets/{nordic}/rules");
        client.put(&path, json!({ "rules": [rule] })).await.ok();
        let changed_at = async || {
            let row = reoxide_entity::rule_set::Entity::find_by_id(nordic).one(&world.db).await;
            row.unwrap().unwrap().updated_at
        };
        let before = changed_at().await;
        let answer = client.put(&path, json!({ "rules": [rule] })).await;
        assert_eq!((answer.status, changed_at().await), (204, before), "nothing has changed");

        let campaign = office.campaign("Summer", json!({})).await;
        let (first, second) = (
            office.html_banner(campaign, (468, 60)).await,
            office.html_banner(campaign, (468, 60)).await,
        );
        let uses = |set: i64| {
            json!({
                "rules": [{ "logical": "and", "type": "rule_set", "op": "any_of", "ids": [set] }],
                "total_cap": 0, "session_cap": 0, "block_seconds": 0,
            })
        };
        client.put(&format!("/banners/{first}/rules"), uses(nordic)).await.ok();
        client.put(&format!("/banners/{second}/rules"), uses(readers)).await.ok();
        client.delete(&format!("/rule-sets/{nordic}")).await.ok();
        let rules = async |banner: i64| {
            let row = banner::Entity::find_by_id(banner).one(&world.db).await.unwrap().unwrap();
            serde_json::to_value(row.rules).unwrap()
        };
        assert_eq!(rules(first).await, json!([]));
        assert_eq!(rules(second).await, uses(readers)["rules"]);
        office.server.stop(&world).await;
    });
}

#[test]
fn trackers_only_take_what_belongs_to_their_advertiser() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let form = json!({
            "advertiser_id": office.agency.advertiser.id, "name": "Shop", "description": "",
            "status": "approved", "kind": "sale", "view_window": 60, "click_window": 120,
            "link_campaigns": false,
        });
        let tracker = id(client.post("/trackers", form).await.ok());
        let advertiser = json!({
            "name": "Other", "contact": "Someone", "email": "someone@example.com",
            "report": false, "report_interval": 7, "report_status_changes": false,
            "one_campaign_per_page": false, "comments": "",
        });
        let other = id(client.post("/advertisers", advertiser).await.ok());
        let theirs = office.campaign("Theirs", json!({ "advertiser_id": other })).await;
        let links = json!({ "links": [{ "id": theirs, "status": "approved" }] });
        client.put(&format!("/trackers/{tracker}/campaigns"), links).await.fails(404);

        let path = format!("/trackers/{tracker}/variables");
        let variable = |id: Value, name: &str, websites: Value| {
            json!({
                "id": id, "name": name, "description": "", "data_type": "numeric",
                "purpose": null, "reject_if_empty": false, "is_unique": false,
                "unique_window": 0, "code": "", "hidden": false, "websites": websites,
            })
        };
        let form = |variable: Value| json!({ "variable_method": "js", "variables": [variable] });
        let rule = "Only letters, digits and underscores, and no digit at the start";
        for (name, message) in [("", "Required"), ("a-b", rule)] {
            let wrong = form(variable(json!(null), name, json!([])));
            let problem = client.put(&path, wrong).await.fails(422);
            assert_eq!(problem["fields"], json!({ "variables.0.name": message }), "{name}");
        }
        let unknown = form(variable(json!(i64::MAX), "total", json!([])));
        client.put(&path, unknown).await.fails(404);
        let elsewhere = world.agency().await.website.id;
        let foreign = form(variable(json!(null), "total", json!([elsewhere])));
        client.put(&path, foreign).await.fails(404);
        office.server.stop(&world).await;
    });
}

#[test]
fn campaigns_are_listed_by_advertiser_and_copied_with_their_trackers() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let own = office.agency.advertiser.id;
        let advertiser = json!({
            "name": "Other", "contact": "Someone", "email": "someone@example.com",
            "report": false, "report_interval": 7, "report_status_changes": false,
            "one_campaign_per_page": false, "comments": "",
        });
        let other = id(client.post("/advertisers", advertiser).await.ok());
        let summer = office.campaign("Summer", json!({})).await;
        office.campaign("Theirs", json!({ "advertiser_id": other })).await;
        let listed = client.get(&format!("/campaigns?advertiser_id={own}")).await.ok();
        let names: Vec<_> = listed.as_array().unwrap().iter().map(|row| &row["name"]).collect();
        assert_eq!(names, [&json!("Summer")]);
        let counted = client.get("/advertisers").await.ok();
        let counts: Vec<_> = counted
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row["id"].as_i64().unwrap(), row["campaigns"].as_i64().unwrap()))
            .collect();
        assert_eq!(counts, [(own, 1), (other, 1)]);

        let form = json!({
            "advertiser_id": own, "name": "Shop", "description": "", "status": "approved",
            "kind": "sale", "view_window": 60, "click_window": 120, "link_campaigns": false,
        });
        let tracker = id(client.post("/trackers", form).await.ok());
        let links = json!({ "links": [{ "id": summer, "status": "pending" }] });
        client.put(&format!("/trackers/{tracker}/campaigns"), links).await.ok();
        let copy = id(client.post(&format!("/campaigns/{summer}/copies"), json!({})).await.ok());
        let linked = campaign_tracker::Entity::find().all(&world.db).await.unwrap();
        let mut linked: Vec<_> =
            linked.iter().map(|row| (row.campaign_id, row.tracker_id)).collect();
        linked.sort_unstable();
        assert_eq!(linked, [(summer, tracker), (copy, tracker)]);

        // Moving it to where it is changes nothing, not even its trackers.
        let path = format!("/campaigns/{summer}/advertiser");
        let answer = client.put(&path, json!({ "advertiser_id": own })).await;
        assert_eq!(answer.status, 204);
        assert_eq!(campaign_tracker::Entity::find().count(&world.db).await.unwrap(), 2);
        let names = reoxide_server::admin::campaigns::names(&world.db, &[summer, copy]).await;
        let names = names.unwrap();
        assert_eq!(names[&summer], "Summer");
        assert_eq!(names.len(), 2);
        office.server.stop(&world).await;
    });
}

#[test]
fn chains_stay_as_long_as_the_zones_fit_each_other() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let top = office.zone("Top", "banner", Some((468, 60))).await;
        let any = office.zone("Any size", "banner", None).await;
        let bottom = office.zone("Bottom", "banner", Some((468, 60))).await;
        let advanced = |chain: i64| {
            json!({
                "chain_zone_id": chain, "total_cap": 0, "session_cap": 0, "block_seconds": 0,
                "show_capped_without_cookie": false, "prepend": "", "append": "",
                "append_always": false,
            })
        };
        client.put(&format!("/zones/{top}/advanced"), advanced(any)).await.ok();
        client.put(&format!("/zones/{any}/advanced"), advanced(bottom)).await.ok();
        let shape = |kind: &str, size: Option<(i32, i32)>| {
            json!({
                "name": "Zone", "description": "", "kind": kind, "width": size.map(|size| size.0),
                "height": size.map(|size| size.1), "comments": "",
            })
        };
        let chain = async |zone: i64| {
            let row = zone::Entity::find_by_id(zone).one(&world.db).await.unwrap();
            row.unwrap().chain_zone_id
        };
        // A zone of any size fits before and after every other.
        client.put(&format!("/zones/{top}"), shape("banner", Some((728, 90)))).await.ok();
        client.put(&format!("/zones/{bottom}"), shape("banner", Some((728, 90)))).await.ok();
        assert_eq!((chain(top).await, chain(any).await), (Some(any), Some(bottom)));
        client.put(&format!("/zones/{top}"), shape("text", None)).await.ok();
        assert_eq!(chain(top).await, None, "another kind does not");

        // Nor do emails, whatever brought a chain there.
        let mail = office.zone("Mail", "email", Some((468, 60))).await;
        let other_mail = office.zone("Other mail", "email", Some((468, 60))).await;
        let row = zone::Entity::find_by_id(other_mail).one(&world.db).await.unwrap().unwrap();
        let mut row = row.into_active_model();
        row.chain_zone_id = Set(Some(mail));
        row.update(&world.db).await.unwrap();
        client.put(&format!("/zones/{mail}"), shape("email", Some((300, 250)))).await.ok();
        assert_eq!(chain(other_mail).await, None);
        client.get("/websites/0").await.fails(404);
        office.server.stop(&world).await;
    });
}
