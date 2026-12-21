//! Emails about campaigns. Rules and texts from Revive's `OA_Email`.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use reoxide_core::ecpm::Totals;
use reoxide_entity::enums::{AccountKind, CampaignStatus};
use reoxide_entity::{account, account_user, ad_stat, advertiser, banner, campaign, manager, user};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, DatabaseConnection, DbErr,
    EntityTrait, IntoActiveModel, QueryFilter, QueryOrder,
};

use super::campaigns::{Notice, StopReason, totals};
use crate::mail::{Email, Mailer, Person, one_line};
use crate::preferences::AllPreferences;
use crate::settings::{self, Settings};

const RULE: &str = "=======================================================";

pub struct Notifier<'a> {
    db: &'a DatabaseConnection,
    mailer: &'a Mailer,
    config: settings::Email,
    preferences: AllPreferences,
}

/// A campaign with everybody who has a stake in it.
struct Subject {
    campaign: campaign::Model,
    advertiser: advertiser::Model,
    manager: manager::Model,
}

impl<'a> Notifier<'a> {
    pub async fn new(
        db: &'a DatabaseConnection,
        mailer: &'a Mailer,
        settings: &'a Settings,
    ) -> Result<Self, DbErr> {
        let preferences = AllPreferences::load(db).await?;
        Ok(Self { db, mailer, config: mailer.fixed(&settings.email), preferences })
    }

    fn is_off(&self) -> bool {
        !self.config.enabled || !self.mailer.is_available()
    }

    async fn subject(&self, campaign_id: i64) -> Result<Option<Subject>, DbErr> {
        let found = campaign::Entity::find_by_id(campaign_id)
            .find_also_related(advertiser::Entity)
            .one(self.db)
            .await?;
        let Some((campaign, Some(advertiser))) = found else { return Ok(None) };
        let manager = manager::Entity::find_by_id(advertiser.manager_id).one(self.db).await?;
        Ok(manager.map(|manager| Subject { campaign, advertiser, manager }))
    }

    /// Active users of an account who have an address.
    async fn users(&self, account_id: i64) -> Result<Vec<Person>, DbErr> {
        let users = account_user::Entity::find()
            .filter(account_user::Column::AccountId.eq(account_id))
            .order_by_asc(account_user::Column::UserId)
            .find_also_related(user::Entity)
            .all(self.db)
            .await?;
        Ok(users
            .into_iter()
            .filter_map(|(_, user)| user.filter(|user| user.active && !user.email.is_empty()))
            .map(|user| Person::new(&user.name, &user.email))
            .collect())
    }

    /// The contact of the advertiser and its users, each address once.
    async fn advertiser_people(
        &self,
        advertiser: &advertiser::Model,
    ) -> Result<Vec<Person>, DbErr> {
        let contact = Person::new(&advertiser.contact, &advertiser.email);
        let mut people = self.users(advertiser.account_id).await?;
        people.push(contact);
        let mut seen = HashSet::new();
        people.retain(|person| {
            !person.address.is_empty() && seen.insert(person.address.to_lowercase())
        });
        Ok(people)
    }

    /// Advertisers know their manager, not the company that runs the server.
    fn sender(&self, manager: Option<&manager::Model>) -> Person {
        let manager =
            manager.filter(|manager| self.config.use_manager_details && !manager.email.is_empty());
        match manager {
            Some(manager) => {
                let name =
                    if manager.contact.is_empty() { &manager.name } else { &manager.contact };
                Person::new(name, &manager.email)
            }
            None => Person::new(&self.config.from_name, &self.config.from_address),
        }
    }

    fn regards(&self, manager: Option<&manager::Model>) -> String {
        let join = |parts: [&str; 2]| {
            let parts: Vec<_> = parts.into_iter().map(one_line).filter(|p| !p.is_empty()).collect();
            parts.join(", ")
        };
        let manager = manager.filter(|_| self.config.use_manager_details);
        let name = manager
            .map(|manager| join([&manager.contact, &manager.name]))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| join([&self.config.from_name, &self.config.from_company]));
        if name.is_empty() { name } else { format!("Regards,\n   {name}") }
    }

    fn campaign_head(&self, campaign: &campaign::Model) -> String {
        let name = one_line(&campaign.name);
        let url = format!("{}/statistics/campaigns/{}", self.mailer.admin_url, campaign.id);
        format!("\nCampaign [id{}] {name}\n{url}\n{RULE}\n\n", campaign.id)
    }

    async fn campaign_text(&self, campaign: &campaign::Model) -> Result<String, DbErr> {
        let mut text = self.campaign_head(campaign);
        for banner in banners(self.db, campaign.id).await? {
            let _ = writeln!(text, " Banner  [id{}] {}", banner.id, one_line(&banner.name));
            if !banner.click_url.is_empty() {
                let _ = writeln!(text, "  linked to: {}", one_line(&banner.click_url));
            }
            text.push('\n');
        }
        Ok(text)
    }

    /// Emails about campaigns that have just been started or stopped.
    pub async fn status_changes(
        &self,
        notices: &[Notice],
        now: DateTime<Utc>,
    ) -> Result<(), DbErr> {
        if self.is_off() {
            return Ok(());
        }
        for notice in notices {
            let (id, reasons) = match notice {
                Notice::Started(id) => (*id, None),
                Notice::Stopped(id, reasons) => (*id, Some(reasons)),
            };
            let Some(subject) = self.subject(id).await? else { continue };
            if !subject.advertiser.report_status_changes {
                continue;
            }
            let (title, reason) = match reasons {
                None => (
                    "Campaign activated",
                    "Your campaign shown below has been activated because\n\
                     the campaign activation date has been reached.\n"
                        .to_owned(),
                ),
                Some(reasons) => {
                    let reasons: String = reasons
                        .iter()
                        .map(|reason| format!("\n  - {}", explain(*reason)))
                        .collect();
                    let text = "Your campaign shown below has been deactivated because";
                    ("Campaign deactivated", format!("{text}:{reasons}.\n"))
                }
            };
            let campaign_text = self.campaign_text(&subject.campaign).await?;
            for person in self.advertiser_people(&subject.advertiser).await? {
                let email = Email {
                    kind: "status_mailed",
                    object_id: id,
                    from: self.sender(Some(&subject.manager)),
                    subject: format!("{title}: {}", subject.advertiser.name),
                    text: format!(
                        "Dear {},\n\n{reason}{campaign_text}\n{}",
                        greeting(&person, &subject.advertiser),
                        self.regards(Some(&subject.manager)),
                    ),
                    to: person,
                };
                self.mailer.send(self.db, &self.config, &email).await;
            }
            if reasons.is_some() {
                let preferences = self.preferences.of(subject.advertiser.account_id);
                let today = now.with_timezone(&preferences.timezone).date_naive();
                let advertiser = &subject.advertiser;
                self.delivery_report(advertiser, &subject.manager, today, Some(id)).await?;
            }
        }
        Ok(())
    }

    /// Warns about campaigns that came close to their end between two runs. Comparing the same
    /// counts in both of them makes sure that every warning is sent once.
    pub async fn warnings(
        &self,
        previous: DateTime<Utc>,
        current: DateTime<Utc>,
    ) -> Result<(), DbErr> {
        if self.is_off() || previous >= current {
            return Ok(());
        }
        let campaigns = campaign::Entity::find()
            .filter(campaign::Column::Status.eq(CampaignStatus::Running))
            .filter(
                Condition::any()
                    .add(campaign::Column::EndsAt.is_not_null())
                    .add(campaign::Column::TargetImpressions.gt(0)),
            )
            .order_by_asc(campaign::Column::Id)
            .all(self.db)
            .await?;
        let limited = campaigns.iter().filter(|campaign| campaign.target_impressions > Some(0));
        let ids: Vec<i64> = limited.map(|campaign| campaign.id).collect();
        let until = |time| Condition::all().add(ad_stat::Column::IntervalStart.lt(time));
        let before = totals(self.db, &ids, until(previous)).await?;
        let after = totals(self.db, &ids, until(current)).await?;
        let admin = account::Entity::find()
            .filter(account::Column::Kind.eq(AccountKind::Admin))
            .one(self.db)
            .await?;

        for campaign in campaigns {
            let remaining =
                campaign.target_impressions.filter(|target| *target > 0).map(|target| {
                    let left =
                        |totals: Option<&Totals>| target - totals.map_or(0, |t| t.impressions);
                    (left(before.get(&campaign.id)), left(after.get(&campaign.id)))
                });
            let Some(subject) = self.subject(campaign.id).await? else { continue };
            let mut warned = HashSet::new();
            for group in [AccountKind::Advertiser, AccountKind::Manager, AccountKind::Admin] {
                let account_id = match group {
                    AccountKind::Advertiser => subject.advertiser.account_id,
                    AccountKind::Manager => subject.manager.account_id,
                    _ => match &admin {
                        Some(admin) => admin.id,
                        None => continue,
                    },
                };
                let p = self.preferences.of(account_id);
                let (is_wanted, impressions, days) = match group {
                    AccountKind::Advertiser => (
                        p.warn_email_advertiser,
                        p.warn_email_advertiser_impression_limit,
                        p.warn_email_advertiser_day_limit,
                    ),
                    AccountKind::Manager => (
                        p.warn_email_manager,
                        p.warn_email_manager_impression_limit,
                        p.warn_email_manager_day_limit,
                    ),
                    _ => (
                        p.warn_email_admin,
                        p.warn_email_admin_impression_limit,
                        p.warn_email_admin_day_limit,
                    ),
                };
                if !is_wanted {
                    continue;
                }
                let mut reasons = Vec::new();
                let whose = if group == AccountKind::Advertiser {
                    "Your campaign".to_owned()
                } else {
                    format!("The campaign belonging to {}", one_line(&subject.advertiser.name))
                };
                if impressions > 0
                    && remaining.is_some_and(|(then, now)| now < impressions && then >= impressions)
                {
                    reasons.push(format!(
                        "{whose} shown below has less than {impressions} impressions remaining."
                    ));
                }
                if let Some(end) = campaign.ends_at.filter(|_| days > 0) {
                    let notice = Duration::days(days + 1);
                    if current + notice > end && previous + notice <= end {
                        let date = end.with_timezone(&p.timezone).date_naive();
                        reasons.push(format!("{whose} shown below is due to end on {date}."));
                    }
                }
                if reasons.is_empty() {
                    continue;
                }
                let people = match group {
                    AccountKind::Advertiser => self.advertiser_people(&subject.advertiser).await?,
                    _ => self.users(account_id).await?,
                };
                let manager = (group == AccountKind::Advertiser).then_some(&subject.manager);
                let campaign_text = self.campaign_text(&campaign).await?;
                for person in people {
                    if !warned.insert(person.address.to_lowercase()) {
                        continue;
                    }
                    for reason in &reasons {
                        let email = Email {
                            kind: "warning_mailed",
                            object_id: campaign.id,
                            from: self.sender(manager),
                            to: person.clone(),
                            subject: format!(
                                "Impending campaign expiration: {}",
                                subject.advertiser.name
                            ),
                            text: format!(
                                "Dear {},\n\n{reason}\n\nAs a result, the campaign will soon be \
                                 automatically disabled, and the\nfollowing banners in the \
                                 campaign will also be disabled:\n{campaign_text}\n{}",
                                greeting(&person, &subject.advertiser),
                                self.regards(manager),
                            ),
                        };
                        self.mailer.send(self.db, &self.config, &email).await;
                    }
                }
            }
        }
        Ok(())
    }

    /// Reports to all advertisers that are due for one. Meant to be called once a day.
    pub async fn reports(&self, now: DateTime<Utc>) -> Result<(), DbErr> {
        if self.is_off() {
            return Ok(());
        }
        let advertisers = advertiser::Entity::find()
            .find_both_related(manager::Entity)
            .filter(advertiser::Column::Report.eq(true))
            .order_by_asc(advertiser::Column::Id)
            .all(self.db)
            .await?;
        for (advertiser, manager) in advertisers {
            let timezone = self.preferences.of(advertiser.account_id).timezone;
            let today = now.with_timezone(&timezone).date_naive();
            let is_due = advertiser.report_last_date.is_none_or(|last| {
                (today - last).num_days() >= i64::from(advertiser.report_interval.max(1))
            });
            if is_due {
                self.delivery_report(&advertiser, &manager, today, None).await?;
            }
        }
        Ok(())
    }

    /// Sends the statistics since the last report: up to yesterday for all running campaigns, or
    /// up to now for the one that has just stopped.
    async fn delivery_report(
        &self,
        advertiser: &advertiser::Model,
        manager: &manager::Model,
        today: NaiveDate,
        only: Option<i64>,
    ) -> Result<(), DbErr> {
        if !advertiser.report {
            return Ok(());
        }
        let timezone = self.preferences.of(advertiser.account_id).timezone;
        let last_day = if only.is_some() { today } else { today - Duration::days(1) };
        let period = Period { from: advertiser.report_last_date, to: last_day, timezone };
        let mut campaigns =
            campaign::Entity::find().filter(campaign::Column::AdvertiserId.eq(advertiser.id));
        campaigns = match only {
            Some(id) => campaigns.filter(campaign::Column::Id.eq(id)),
            None => campaigns.filter(campaign::Column::Status.eq(CampaignStatus::Running)),
        };
        let campaigns = campaigns.order_by_asc(campaign::Column::Id).all(self.db).await?;
        let (mut text, mut delivered) = (String::new(), 0);
        for campaign in campaigns {
            text.push_str(&self.campaign_head(&campaign));
            let (statistics, count) = self.statistics(campaign.id, &period).await?;
            delivered += count;
            if statistics.is_empty() {
                text.push_str("There are no statistics available for this campaign\n\n\n");
            }
            text.push_str(&statistics);
        }
        if delivered == 0 {
            return Ok(());
        }
        let span = match period.from {
            Some(from) => format!("This report includes statistics from {from} up to {last_day}."),
            None => format!("This report includes all statistics up to {last_day}."),
        };
        let mut is_sent = false;
        for person in self.advertiser_people(advertiser).await? {
            let email = Email {
                kind: "report_mailed",
                object_id: advertiser.id,
                from: self.sender(Some(manager)),
                subject: format!("Advertiser report: {}", advertiser.name),
                text: format!(
                    "Dear {},\n\nBelow you will find the banner statistics for {}:\n{span}\n\n\
                     {text}\n{}",
                    greeting(&person, advertiser),
                    one_line(&advertiser.name),
                    self.regards(Some(manager)),
                ),
                to: person,
            };
            is_sent |= self.mailer.send(self.db, &self.config, &email).await;
        }
        // A report about one campaign says nothing about the others.
        if is_sent && only.is_none() {
            let mut row = advertiser.clone().into_active_model();
            row.report_last_date = Set(Some(today));
            row.update(self.db).await?;
        }
        Ok(())
    }

    /// Statistics of a campaign by banner and day, and the number of events in the period.
    async fn statistics(&self, campaign_id: i64, period: &Period) -> Result<(String, i64), DbErr> {
        let mut by_banner: BTreeMap<i64, Vec<ad_stat::Model>> = BTreeMap::new();
        let rows = ad_stat::Entity::find().filter(ad_stat::Column::CampaignId.eq(campaign_id));
        for row in rows.all(self.db).await? {
            by_banner.entry(row.banner_id).or_default().push(row);
        }
        let banners = banner::Entity::find()
            .filter(banner::Column::Id.is_in(by_banner.keys().copied()))
            .all(self.db)
            .await?;
        let (mut text, mut delivered) = (String::new(), 0);
        for (id, rows) in &by_banner {
            let banner = banners.iter().find(|banner| banner.id == *id);
            type Count = fn(&ad_stat::Model) -> i64;
            let counts: [(&str, Count); 3] = [
                ("Impressions", |row| row.impressions),
                ("Clicks", |row| row.clicks),
                ("Conversions", |row| row.conversions),
            ];
            let sum = |value: Count| rows.iter().map(value).sum::<i64>();
            if counts.iter().all(|(_, value)| sum(*value) == 0) {
                continue;
            }
            let name = banner.map_or("Deleted banner".into(), |banner| one_line(&banner.name));
            let _ = writeln!(text, " Banner  [id{id}] {name}");
            if let Some(banner) = banner.filter(|banner| !banner.click_url.is_empty()) {
                let _ = writeln!(text, "  linked to: {}", one_line(&banner.click_url));
            }
            text.push_str(" ------------------------------------------------------\n");
            for (name, value) in counts.into_iter().filter(|(_, value)| sum(*value) > 0) {
                let line = |text: &mut String, label: &str, number: i64| {
                    let _ = writeln!(text, " {label:>20}: {:>15}", grouped(number));
                };
                line(&mut text, &format!("{name} (Total)"), sum(value));
                let mut days: BTreeMap<NaiveDate, i64> = BTreeMap::new();
                for row in rows.iter().filter(|row| value(row) > 0) {
                    if let Some(day) = period.day(row.interval_start) {
                        *days.entry(day).or_default() += value(row);
                    }
                }
                let total: i64 = days.values().sum();
                delivered += total;
                if days.is_empty() {
                    let _ =
                        writeln!(text, "  No {name} were logged during the span of this report");
                } else {
                    for (day, number) in days.iter().rev() {
                        line(&mut text, &day.to_string(), *number);
                    }
                    line(&mut text, "Total this period", total);
                }
                text.push('\n');
            }
        }
        Ok((text, delivered))
    }
}

struct Period {
    from: Option<NaiveDate>,
    to: NaiveDate,
    timezone: Tz,
}

impl Period {
    fn day(&self, at: DateTime<Utc>) -> Option<NaiveDate> {
        let day = at.with_timezone(&self.timezone).date_naive();
        (self.from.is_none_or(|from| day >= from) && day <= self.to).then_some(day)
    }
}

/// Whether a new day has begun since the last run. Daily work is done then.
pub fn is_new_day(previous: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    let midnight = Utc.from_utc_datetime(&now.date_naive().and_time(NaiveTime::MIN));
    previous.is_none_or(|previous| previous < midnight)
}

async fn banners(db: &DatabaseConnection, campaign_id: i64) -> Result<Vec<banner::Model>, DbErr> {
    banner::Entity::find()
        .filter(banner::Column::CampaignId.eq(campaign_id))
        .order_by_asc(banner::Column::Id)
        .all(db)
        .await
}

fn greeting(person: &Person, advertiser: &advertiser::Model) -> String {
    [&person.name, &advertiser.contact, &advertiser.name]
        .into_iter()
        .map(|name| one_line(name))
        .find(|name| !name.is_empty())
        .unwrap_or_else(|| "Sir/Madam".into())
}

fn explain(reason: StopReason) -> &'static str {
    match reason {
        StopReason::Impressions => "there are no Impressions remaining",
        StopReason::Clicks => "there are no Clicks remaining",
        StopReason::Conversions => "there are no Sales remaining",
        StopReason::Date => "the expiration date has been reached",
    }
}

/// 1234567 as 1,234,567.
fn grouped(number: i64) -> String {
    let digits = number.unsigned_abs().to_string();
    let mut output = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            output.push(',');
        }
        output.push(digit);
    }
    if number < 0 { format!("-{output}") } else { output }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_grouped() {
        let numbers = [0, 999, 1000, 1_234_567, -5000].map(grouped);
        assert_eq!(numbers, ["0", "999", "1,000", "1,234,567", "-5,000"]);
    }

    #[test]
    fn days_begin_at_midnight() {
        let at = |time: &str| time.parse::<DateTime<Utc>>().unwrap();
        assert!(is_new_day(None, at("2026-12-19T10:00:00Z")));
        assert!(is_new_day(Some(at("2026-12-18T23:00:00Z")), at("2026-12-19T00:00:05Z")));
        assert!(!is_new_day(Some(at("2026-12-19T00:00:00Z")), at("2026-12-19T23:59:00Z")));
    }
}
