//! The interface itself: its files, and its page for every address that is not something else.

use std::sync::Arc;

use axum::extract::State;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG, IF_NONE_MATCH, REFERRER_POLICY,
    X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use reoxide_webui::Asset;

use crate::app::App;
use crate::options::requested_host;

/// Scripts only come from the server itself. Components set some styles on elements, and
/// previews load images and videos from anywhere. A chosen video is read before it is uploaded.
const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: https: http:; media-src blob: https: http:; font-src 'self'; connect-src 'self'; frame-src 'self'; \
    form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

const NOT_BUILT: &str = "This server was built without the admin interface. Run `npm run build` \
    and build the server again.";

/// Only for GET and HEAD: the router answers other methods itself.
pub async fn show(State(app): State<Arc<App>>, uri: Uri, headers: HeaderMap) -> Response {
    if !app.options.is_admin_host(requested_host(&headers)) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = uri.path().trim_start_matches('/');
    if let Some(file) = reoxide_webui::file(path) {
        return answer(file, &headers);
    }
    // A missing script must not turn into a page.
    if path.starts_with("assets/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    built(reoxide_webui::page(), &headers)
}

/// The page, or why there is none.
fn built(page: Option<Asset>, headers: &HeaderMap) -> Response {
    match page {
        Some(page) => answer(page, headers),
        None => (StatusCode::SERVICE_UNAVAILABLE, NOT_BUILT).into_response(),
    }
}

fn answer(asset: Asset, request: &HeaderMap) -> Response {
    let etag = format!("\"{}\"", asset.etag);
    let cache = if asset.is_immutable {
        "public, max-age=31536000, immutable"
    } else {
        // Asks every time whether there is a new version.
        "no-cache"
    };
    let is_known = request
        .get(IF_NONE_MATCH)
        .and_then(|known| known.to_str().ok())
        // Proxies that compress the answer mark the tag as weak.
        .is_some_and(|known| known.trim_start_matches("W/") == etag);
    let mut response = if is_known {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        asset.content.into_response()
    };
    let headers = response.headers_mut();
    let fixed: [(HeaderName, &'static str); 5] = [
        (CACHE_CONTROL, cache),
        (CONTENT_SECURITY_POLICY, POLICY),
        (X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (X_FRAME_OPTIONS, "DENY"),
        // Links to set a password contain a secret.
        (REFERRER_POLICY, "no-referrer"),
    ];
    for (name, value) in fixed {
        headers.insert(name, HeaderValue::from_static(value));
    }
    for (name, value) in [(CONTENT_TYPE, asset.media_type), (ETAG, etag)] {
        headers.insert(name, value.parse().expect("made of plain characters"));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_server_built_without_the_interface_says_how_to_build_it() {
        let response = built(None, &HeaderMap::new());
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("npm run build"));
    }
}
