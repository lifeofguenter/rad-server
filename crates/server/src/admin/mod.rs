//! The API of the admin interface.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use sea_orm::sea_query::extension::postgres::PgExpr;
use sea_orm::sea_query::{Expr, Func, IntoColumnRef, LikeExpr, SimpleExpr};
use serde::{Deserialize, Deserializer};
use tower_http::compression::CompressionLayer;
use tower_http::timeout::TimeoutLayer;

use crate::app::App;
use crate::options::requested_host;

pub mod access;
pub mod accounts;
pub mod audit;
pub mod banners;
pub mod campaigns;
pub mod conversions;
pub mod error;
pub mod factors;
pub mod global_settings;
mod linger;
pub mod links;
pub mod login;
pub mod own_preferences;
mod pages;
pub mod passwords;
pub mod reports;
pub mod rule_sets;
pub mod session;
pub mod setup;
pub mod sheets;
pub mod statistics;
pub mod system;
pub mod tags;
pub mod timezones;
pub mod trackers;
pub mod uploads;
pub mod zones;

use error::Error;

const MAX_BODY: usize = 2 * 1024 * 1024;
/// Long enough to upload an archive over a slow line.
const TIMEOUT: Duration = Duration::from_secs(600);

pub fn router(app: &Arc<App>) -> Router<Arc<App>> {
    let api = Router::new()
        .route("/session/account", put(session::switch))
        .route("/session/accounts", get(session::accounts))
        .route("/me/name", put(session::change_name))
        .route("/me/email", put(session::change_email))
        .route("/me/password", put(session::change_password))
        .merge(login::router())
        .merge(setup::router())
        .merge(factors::router())
        .merge(accounts::router())
        .merge(campaigns::router())
        .merge(banners::router())
        .merge(zones::router())
        .merge(links::router())
        .merge(trackers::router())
        .merge(rule_sets::router())
        .merge(statistics::router())
        .merge(conversions::router())
        .merge(own_preferences::router())
        .merge(global_settings::router())
        .merge(system::router())
        .merge(reports::router())
        .merge(tags::router())
        .fallback(async || Error::NotFound)
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(TimeoutLayer::with_status_code(StatusCode::SERVICE_UNAVAILABLE, TIMEOUT));
    // Files are compressed while they are sent. Browsers keep them, so that is rare.
    let pages = get(pages::show).layer(CompressionLayer::new());
    Router::new().nest("/api", api).fallback_service(pages.with_state(app.clone()))
}

/// Refuses requests that were not made by the interface itself.
async fn guard(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if !app.options.is_admin_host(requested_host(headers)) {
        return Error::NotFound.into_response();
    }
    // Other websites, and ads on this host, can only send this header after asking for
    // permission, which nobody gives them.
    let is_safe = matches!(*request.method(), Method::GET | Method::HEAD);
    if !is_safe && !headers.contains_key("x-requested-with") {
        return Error::Forbidden.into_response();
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// How many rows to leave out and how many to load for a page of a list. The last page stands in
/// for those behind it, as a list can get shorter while somebody looks at it.
pub fn page(page: Option<u64>, per_page: Option<u64>, most: u64, total: u64) -> (u64, u64) {
    let per_page = per_page.unwrap_or(25).clamp(1, most);
    let last = total.div_ceil(per_page).max(1);
    ((page.unwrap_or(1).clamp(1, last) - 1) * per_page, per_page)
}

/// Whether a column contains a text, ignoring case.
pub fn contains(column: impl IntoColumnRef, text: &str) -> SimpleExpr {
    let escaped = text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    // A backslash is what Postgres escapes with by default. Naming it makes SeaQuery write an
    // invalid ILIKE.
    Expr::col(column).ilike(LikeExpr::new(format!("%{escaped}%")))
}

/// Whether a column has this value, ignoring case.
pub fn equals_ignoring_case(column: impl IntoColumnRef, text: &str) -> SimpleExpr {
    use sea_orm::sea_query::ExprTrait;
    Expr::expr(Func::lower(Expr::col(column))).eq(text.to_lowercase())
}

/// For names and addresses people type or paste.
pub fn trimmed<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(String::deserialize(deserializer)?.trim().to_owned())
}

/// An API type with some columns of a row.
macro_rules! view {
    ($(#[$meta:meta])* $name:ident of $model:ty { $($field:ident: $kind:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
        #[ts(export)]
        pub struct $name { $(pub $field: $kind),* }

        impl From<$model> for $name {
            fn from(row: $model) -> Self {
                Self { $($field: row.$field),* }
            }
        }
    };
}
pub(crate) use view;

/// Answer to a request that created something.
#[derive(Debug, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct Created {
    pub id: i64,
}

#[cfg(test)]
mod tests {
    use sea_orm::{DbBackend, EntityTrait, QueryFilter, QueryTrait};

    use super::contains;
    use reoxide_entity::account;

    #[test]
    fn searches_take_wildcards_literally() {
        let filter = contains(account::Column::Name, "100%_a\\b");
        let query = account::Entity::find().filter(filter).build(DbBackend::Postgres);
        let sql = query.to_string();
        assert!(sql.contains(r#"ILIKE E'%100\\%\\_a\\\\b%'"#), "{sql}");
        assert!(!sql.contains("ESCAPE"), "{sql}");
    }
}
