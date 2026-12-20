//! Password hashes, and links to set a new password.

use std::sync::LazyLock;

use argon2::Argon2;
use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash};
use redis::AsyncCommands;
use reoxide_entity::user;
use sea_orm::EntityTrait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use super::error::Error;
use crate::app::App;
use crate::mail::{Email, Person, one_line};

/// Each hash takes 19 MiB of memory for a moment, which logins must not take from delivery.
static HASHING: Semaphore = Semaphore::const_new(2);

const RESET_SECONDS: u64 = 24 * 3600;
const WELCOME_SECONDS: u64 = 7 * 24 * 3600;

async fn hashing<T: Send + 'static>(
    work: impl FnOnce(Argon2<'static>) -> T + Send + 'static,
) -> anyhow::Result<T> {
    let _permit = HASHING.acquire().await?;
    Ok(tokio::task::spawn_blocking(move || work(Argon2::default())).await?)
}

pub async fn hash(password: &str) -> anyhow::Result<String> {
    let password = password.to_owned();
    let hash = hashing(move |argon2| {
        argon2.hash_password(password.as_bytes()).map(|hash| hash.to_string())
    });
    hash.await?.map_err(|error| anyhow::anyhow!("password cannot be hashed: {error}"))
}

/// Takes as long for users that do not exist or have no password.
pub async fn verify(password: &str, hash: Option<&str>) -> anyhow::Result<bool> {
    static NOBODY: LazyLock<String> = LazyLock::new(|| {
        let hash = Argon2::default().hash_password(random_token().as_bytes());
        hash.expect("the parameters are valid").to_string()
    });
    let (password, hash) = (password.to_owned(), hash.map(str::to_owned));
    let is_right = hashing(move |argon2| {
        let exists = hash.is_some();
        let is_right = PasswordHash::new(hash.as_ref().unwrap_or(&NOBODY))
            .is_ok_and(|hash| argon2.verify_password(password.as_bytes(), &hash).is_ok());
        is_right && exists
    });
    is_right.await
}

pub fn random_token() -> String {
    let bytes: [u8; 32] = rand::random();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Tokens are stored as hashes, so that nobody can use what they read in Redis.
pub fn digest(token: &str) -> String {
    Sha256::digest(token).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn key(token: &str) -> String {
    format!("password-link:{}", digest(token))
}

/// Whom a link was made for.
#[derive(Debug, Serialize, Deserialize)]
struct Link {
    user_id: i64,
    /// Changes with the password and the email address, which ends all links sent before.
    mark: String,
}

impl Link {
    fn of(user: &user::Model) -> Self {
        let password = user.password_hash.as_deref().unwrap_or_default();
        Self { user_id: user.id, mark: digest(&format!("{password}\n{}", user.email)) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Welcome,
    Forgotten,
}

/// Sends a link to set a password. If no email can be sent, the link is returned instead.
pub async fn send_link(
    app: &App,
    user: &user::Model,
    reason: Reason,
) -> Result<Option<String>, Error> {
    let token = random_token();
    let seconds = if reason == Reason::Welcome { WELCOME_SECONDS } else { RESET_SECONDS };
    let stored = serde_json::to_string(&Link::of(user)).expect("plain data");
    app.redis.clone().set_ex::<_, _, ()>(key(&token), stored, seconds).await?;
    let link = format!("{}/password/{token}", app.options.admin_address());
    let settings = &app.snapshot.load().settings;
    let name = settings.interface.name();
    let (subject, text) = match reason {
        Reason::Welcome => (
            format!("Welcome to {name}: set up your password"),
            format!(
                "A user has been created for you on {name}.\n\nYour username is: {}\n\n\
                 Set your password here within 7 days:\n{link}",
                user.username
            ),
        ),
        Reason::Forgotten => (
            format!("Reset your {name} password"),
            format!(
                "Somebody has asked to reset your {name} password.\n\nYour username is: {}\n\n\
                 Set a new password here within 24 hours:\n{link}\n\n\
                 If you have not asked for this, you can ignore this email.",
                user.username
            ),
        ),
    };
    // Links must not end up in the event log, where others could use them.
    let config =
        crate::settings::Email { log_outgoing: false, ..app.mailer.fixed(&settings.email) };
    let email = Email {
        kind: "password_mailed",
        object_id: user.id,
        from: Person::new(&config.from_name, &config.from_address),
        to: Person::new(&user.name, &user.email),
        subject,
        text: format!("Dear {},\n\n{text}\n", one_line(&user.name)),
    };
    let is_sent = app.mailer.send(&app.db, &config, &email).await;
    Ok((!is_sent).then_some(link))
}

/// The user a link was made for.
pub async fn user_of_link(app: &App, token: &str) -> Result<user::Model, Error> {
    let stored: Option<String> = app.redis.clone().get(key(token)).await?;
    let link = stored.and_then(|stored| serde_json::from_str::<Link>(&stored).ok());
    let user = match &link {
        Some(link) => user::Entity::find_by_id(link.user_id).one(&app.db).await?,
        None => None,
    };
    user.filter(|user| link.is_some_and(|link| link.mark == Link::of(user).mark))
        .ok_or_else(|| Error::refused("This link has expired. Please ask for a new one"))
}

pub async fn forget_link(app: &App, token: &str) -> Result<(), Error> {
    Ok(app.redis.clone().del::<_, ()>(key(token)).await?)
}

pub fn check_length(app: &App, password: &str) -> Result<(), Error> {
    let shortest = app.snapshot.load().settings.security.password_min_length;
    if password.chars().count() < shortest {
        return Err(Error::field("password", format!("At least {shortest} characters")));
    }
    if password.len() > 1024 {
        return Err(Error::field("password", "Too long"));
    }
    Ok(())
}
