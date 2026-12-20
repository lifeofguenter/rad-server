//! What people find in their inbox. Every kind of email goes to Mailpit, which checks the HTML against
//! what mail clients support and asks SpamAssassin what it makes of it.

mod common;

use chrono::{DateTime, Utc};
use common::{World, run};
use reoxide_entity::enums::AccountKind;
use reoxide_entity::{ad_stat, campaign, manager, user};
use reoxide_server::admin::passwords::{self, Reason};
use reoxide_server::app::App;
use reoxide_server::maintenance;
use reoxide_server::settings::Settings;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel};
use serde_json::Value;
use testcontainers_modules::testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, GenericImage, ImageExt};

const MAILPIT: (&str, &str) = ("axllent/mailpit", "v1.35.1");
/// It has no version tags.
const SPAMASSASSIN: (&str, &str) = ("axllent/spamassassin", "latest");
/// Points SpamAssassin may give a short email for having a picture, the logo. It takes 5 for spam,
/// and no other rule may add any.
const MOST_POINTS_FOR_THE_LOGO: f64 = 3.0;
const LOGO_RULES: &str = "HTML_IMAGE_ONLY_";
/// Share of the HTML that mail clients support, weighted by how many people use them.
const LEAST_SUPPORT: f64 = 95.0;
/// As RFC 5322 recommends. Longer lines are only addresses, which must not be broken.
const LONGEST_LINE: usize = 78;
const LOGO: &[u8] = include_bytes!("../src/mail/logo.png");

/// Mailpit, and SpamAssassin next to it.
struct Inbox {
    smtp_url: String,
    api: String,
    _mailpit: ContainerAsync<GenericImage>,
    _spamassassin: ContainerAsync<GenericImage>,
}

impl Inbox {
    async fn start() -> Self {
        let network = format!("reoxide-mail-{}", uuid::Uuid::now_v7());
        let spamd = format!("{network}-spamassassin");
        let (name, tag) = SPAMASSASSIN;
        let spamassassin = GenericImage::new(name, tag)
            .with_wait_for(WaitFor::message_on_either_std("server started"))
            .with_network(&network)
            .with_container_name(&spamd)
            .start()
            .await
            .unwrap();
        let (name, tag) = MAILPIT;
        let mailpit = GenericImage::new(name, tag)
            .with_exposed_port(1025.tcp())
            .with_exposed_port(8025.tcp())
            .with_wait_for(WaitFor::message_on_either_std("accessible via"))
            .with_network(&network)
            .with_env_var("MP_ENABLE_SPAMASSASSIN", format!("{spamd}:783"))
            .start()
            .await
            .unwrap();
        let port = async |inside: u16| mailpit.get_host_port_ipv4(inside.tcp()).await.unwrap();
        Self {
            smtp_url: format!("smtp://127.0.0.1:{}", port(1025).await),
            api: format!("http://127.0.0.1:{}/api/v1", port(8025).await),
            _mailpit: mailpit,
            _spamassassin: spamassassin,
        }
    }

    async fn get(&self, path: &str) -> Value {
        let answer = reqwest::get(format!("{}{path}", self.api)).await.unwrap();
        assert!(answer.status().is_success(), "{path}: {}", answer.status());
        answer.json().await.unwrap()
    }

    async fn bytes(&self, path: &str) -> Vec<u8> {
        let answer = reqwest::get(format!("{}{path}", self.api)).await.unwrap();
        answer.bytes().await.unwrap().to_vec()
    }

    async fn messages(&self) -> Vec<Value> {
        let list = self.get("/messages?limit=100").await;
        let mut messages = Vec::new();
        for summary in list["messages"].as_array().unwrap() {
            messages.push(self.get(&format!("/message/{}", summary["ID"].as_str().unwrap())).await);
        }
        messages
    }

    /// What is wrong with one email, if anything.
    async fn problems(&self, message: &Value) -> Vec<String> {
        let id = message["ID"].as_str().unwrap();
        let mut problems = Vec::new();
        let (text, page) = (message["Text"].as_str().unwrap(), message["HTML"].as_str().unwrap());
        if text.trim().is_empty() || page.trim().is_empty() {
            problems.push("there is no text or no HTML".into());
        }
        for line in text.lines() {
            let is_address = !line.trim().contains(' ') && line.contains("://");
            if line.chars().count() > LONGEST_LINE && !is_address {
                problems.push(format!("a line is too long: {line}"));
            }
            if line.contains('<') && line.contains('>') {
                problems.push(format!("the text has markup: {line}"));
            }
        }
        // Spam filters compare the two.
        let words = |text: &str| -> Vec<String> {
            let words = text.split_whitespace().filter(|word| !is_rule(word));
            words.map(str::to_owned).collect()
        };
        let shown = visible(page);
        if words(text) != words(&shown) {
            problems.push(format!("the HTML says something else:\n{text}\n---\n{shown}"));
        }

        let inline = message["Inline"].as_array().unwrap();
        match inline.as_slice() {
            [logo] if logo["ContentType"] == "image/png" && logo["ContentID"] == "logo@reoxide" => {
                let part = logo["PartID"].as_str().unwrap();
                if self.bytes(&format!("/message/{id}/part/{part}")).await != LOGO {
                    problems.push("the logo is broken".into());
                }
            }
            _ => problems.push(format!("there is no logo: {inline:?}")),
        }
        if !page.contains(r#"src="cid:logo@reoxide""#) {
            problems.push("the HTML does not show the logo".into());
        }
        let attachments = message["Attachments"].as_array().unwrap();
        if !attachments.is_empty() {
            problems.push(format!("there are attachments: {attachments:?}"));
        }
        // Relays add one of their own if there is none.
        let sender = message["From"]["Address"].as_str().unwrap();
        let domain = sender.rsplit_once('@').map_or("", |(_, domain)| domain);
        let message_id = message["MessageID"].as_str().unwrap_or_default();
        if !message_id.ends_with(&format!("@{domain}")) {
            problems.push(format!("the Message-ID {message_id} is not from {domain}"));
        }

        let html = self.get(&format!("/message/{id}/html-check")).await;
        let support = html["Total"]["Supported"].as_f64().unwrap();
        if support < LEAST_SUPPORT {
            let warnings: Vec<_> = html["Warnings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|warning| warning["Title"].as_str().unwrap_or_default().to_owned())
                .collect();
            problems.push(format!("mail clients support {support:.1}% of the HTML: {warnings:?}"));
        }

        let spam = self.get(&format!("/message/{id}/sa-check")).await;
        if spam["Error"].as_str().is_some_and(|error| !error.is_empty()) {
            problems.push(format!("SpamAssassin failed: {}", spam["Error"]));
        }
        // It takes a point off for mail that came straight from a trusted host, which ours does not
        // always do, so only what adds points counts.
        let mut for_logo = 0.0;
        for rule in spam["Rules"].as_array().unwrap() {
            let (name, points) = (rule["Name"].as_str().unwrap(), rule["Score"].as_f64().unwrap());
            if name.starts_with(LOGO_RULES) {
                for_logo += points;
            } else if points > 0.0 {
                let why = &rule["Description"];
                problems.push(format!("SpamAssassin gives {points} for {name}: {why}"));
            }
        }
        if spam["IsSpam"] == true || for_logo > MOST_POINTS_FOR_THE_LOGO {
            problems.push(format!("SpamAssassin gives {for_logo} for the logo: {}", spam["Rules"]));
        }
        problems
    }
}

fn is_rule(word: &str) -> bool {
    word.len() >= 3
        && (word.bytes().all(|byte| byte == b'=') || word.bytes().all(|byte| byte == b'-'))
}

/// What a reader sees of an HTML email.
fn visible(page: &str) -> String {
    let body = page.split_once("<body").map_or(page, |(_, body)| body);
    let tags = regex::Regex::new(r"<[^>]*>").unwrap();
    let text = tags.replace_all(body.split_once('>').map_or(body, |(_, rest)| rest), " ");
    html_escape::decode_html_entities(&text).into_owned()
}

fn at(time: &str) -> DateTime<Utc> {
    format!("2026-12-{time}Z").parse().unwrap()
}

async fn impressions(
    world: &World,
    start: &str,
    campaign: &campaign::Model,
    banner_id: i64,
    count: i64,
) {
    let row = ad_stat::ActiveModel {
        interval_start: Set(at(start)),
        campaign_id: Set(campaign.id),
        banner_id: Set(banner_id),
        zone_id: Set(1),
        impressions: Set(count),
        clicks: Set(12),
        ..Default::default()
    };
    ad_stat::Entity::insert(row).exec_without_returning(&world.db).await.unwrap();
}

#[test]
fn every_email_reads_well_and_is_not_taken_for_spam() {
    run(async |world: World| {
        let inbox = Inbox::start().await;
        let mut settings = Settings::load(&world.db).await.unwrap();
        settings.email.from_name = "Ad Operations".into();
        settings.email.from_address = "ads@server.example".into();
        settings.email.from_company = "Example Media".into();
        settings.save(&world.db).await.unwrap();

        let agency = world.agency().await;
        let mut row: manager::ActiveModel = agency.manager.clone().into();
        row.contact = Set("Kim Berg".into());
        row.email = Set("kim@agency.example".into());
        row.update(&world.db).await.unwrap();
        let mut row = agency.advertiser.clone().into_active_model();
        row.contact = Set("Alex Smith".into());
        row.email = Set("alex@shop.example".into());
        row.report_status_changes = Set(true);
        row.report = Set(true);
        row.update(&world.db).await.unwrap();
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        let root = world.user(admin, "root", &[]).await;

        // One campaign has run out, and another is about to end.
        let done = world.campaign(&agency, 0).await;
        let mut row = done.clone().into_active_model();
        row.name = Set("Winter jackets".into());
        row.target_impressions = Set(Some(1500));
        let done = row.update(&world.db).await.unwrap();
        let banner = world.html_banner(&done, "ad").await;
        impressions(&world, "16T08:00:00", &done, banner.id, 1500).await;
        let ending = world.campaign(&agency, 0).await;
        let mut row = ending.into_active_model();
        row.name = Set("Summer sale".into());
        row.ends_at = Set(Some(at("18T12:30:00")));
        row.update(&world.db).await.unwrap();

        let mailer =
            reoxide_server::mail::Mailer::new(Some(&inbox.smtp_url), "https://ads.example")
                .unwrap();
        for time in ["16T10:00:05", "16T13:00:05"] {
            maintenance::run(&world.db, &mailer, at(time)).await.unwrap();
        }

        let mut options = world.options("https://ads.example").await;
        options.smtp_url = Some(inbox.smtp_url.clone());
        options.files_url = "https://files.example".into();
        let (app, _task) = App::start(options).await.unwrap();
        let user = user::Entity::find_by_id(root).one(&world.db).await.unwrap().unwrap();
        for reason in [Reason::Welcome, Reason::Forgotten] {
            let link = passwords::send_link(&app, &user, reason).await.unwrap();
            assert_eq!(link, None, "it was sent");
        }

        let messages = inbox.messages().await;
        let mut subjects: Vec<_> = messages
            .iter()
            .map(|message| message["Subject"].as_str().unwrap().to_owned())
            .collect();
        subjects.sort();
        subjects.dedup();
        let expected = [
            "Advertiser report: Advertiser",
            "Campaign deactivated: Advertiser",
            "Impending campaign expiration: Advertiser",
            "Reset your reoxide Ad Server password",
            "Welcome to reoxide Ad Server: set up your password",
        ];
        assert_eq!(subjects, expected);
        let mut failed = Vec::new();
        for message in &messages {
            for problem in inbox.problems(message).await {
                failed.push(format!(
                    "{} to {}: {problem}",
                    message["Subject"], message["To"][0]["Address"]
                ));
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n\n"));
    });
}
