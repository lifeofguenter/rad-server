//! Serves ads and counts what happens to them.

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::get;

use crate::app::App;

pub mod client;
pub mod geo;
pub mod hosts;
pub mod overlays;
pub mod serve;
pub mod tags;
pub mod track;
pub mod video;
pub mod viewer;
pub mod visitor;

/// The fields of a form become part of an address, and browsers and servers limit those.
const FORM_LIMIT: DefaultBodyLimit = DefaultBodyLimit::max(8 * 1024);

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/d/async.js", get(tags::async_script))
        .route("/d/async.json", get(tags::async_ads))
        .route("/d/ad.js", get(tags::script))
        .route("/d/frame", get(tags::frame))
        .route("/d/image", get(tags::image))
        .route("/d/page.js", get(tags::page_script))
        .route("/d/page-ads.js", get(tags::page_ads))
        .route("/d/popup.js", get(overlays::popup_script))
        .route("/d/popup", get(overlays::popup))
        .route("/d/layer.js", get(overlays::layer_script))
        .route("/d/vast", get(video::vast))
        .route("/d/event", get(track::event))
        .route("/d/view", get(track::view))
        .route("/d/click", get(track::click).post(track::click).layer(FORM_LIMIT))
        .route("/d/conversion", get(track::conversion))
        .route("/d/conversion.js", get(track::conversion_script))
        .route("/d/values", get(track::conversion_values))
}
