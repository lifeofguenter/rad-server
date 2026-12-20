//! The interface is served to people who open the admin, and to nobody else.

mod common;

use common::{World, browser, run};

#[test]
fn crawlers_are_sent_away_from_every_host() {
    run(async |world: World| {
        let server =
            world.serve_with(|options| options.admin_url = Some("https://admin.example".into()));
        let server = server.await;
        for host in ["admin.example", "ads.example"] {
            let url = format!("{}/robots.txt", server.url);
            let response = browser().get(url).header("host", host).send().await.unwrap();
            assert_eq!(response.headers()["content-type"], "text/plain; charset=utf-8", "{host}");
            assert_eq!(response.text().await.unwrap(), "User-agent: *\nDisallow: /\n", "{host}");
        }
        server.stop(&world).await;
    });
}

#[test]
fn the_icon_is_where_browsers_look_for_it() {
    run(async |world: World| {
        // The server can be built without the frontend.
        if reoxide_webui::page().is_none() {
            return;
        }
        let server = world.serve().await;
        let icon = server.get(&browser(), "/favicon.ico").await;
        assert_eq!(icon.headers()["content-type"], "image/x-icon");
        assert_eq!(icon.bytes().await.unwrap()[..4], [0, 0, 1, 0], "an icon, not the page");
        server.stop(&world).await;
    });
}

#[test]
fn the_interface_is_embedded() {
    run(async |world: World| {
        let server = world.serve().await;
        let client = browser();
        for path in ["/", "/statistics/campaigns/5", "/password/abc"] {
            let response = server.get(&client, path).await;
            // The server can be built without the frontend. It says so then.
            let Some(page) = reoxide_webui::page() else {
                assert_eq!(response.status(), 503);
                assert!(response.text().await.unwrap().contains("npm run build"));
                continue;
            };
            assert_eq!(response.status(), 200, "{path}");
            let headers = response.headers().clone();
            let policy = headers["content-security-policy"].to_str().unwrap();
            assert!(policy.contains("script-src 'self';"), "{policy}");
            assert!(policy.contains("frame-ancestors 'none'"), "{policy}");
            assert_eq!(headers["referrer-policy"], "no-referrer");
            assert_eq!(headers["cache-control"], "no-cache");
            assert_eq!(response.bytes().await.unwrap(), page.content.as_ref());
            let url = format!("{}{path}", server.url);
            let known = client.get(url).header("if-none-match", &headers["etag"]);
            assert_eq!(known.send().await.unwrap().status(), 304);
        }
        assert_eq!(server.get(&client, "/assets/missing.js").await.status(), 404);
        assert_eq!(server.get(&client, "/api/missing").await.status(), 404);
        let posted = client.post(format!("{}/campaigns", server.url)).send().await.unwrap();
        assert!(posted.status().is_client_error());
        server.stop(&world).await;
    });
}
