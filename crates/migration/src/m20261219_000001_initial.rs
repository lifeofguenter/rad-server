use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

type Reference = (&'static str, &'static str, ForeignKeyAction);

const CASCADE: ForeignKeyAction = ForeignKeyAction::Cascade;
const SET_NULL: ForeignKeyAction = ForeignKeyAction::SetNull;

/// Every foreign key points to the `id` column of the other table.
fn table(
    name: &'static str,
    columns: Vec<ColumnDef>,
    references: &[Reference],
) -> TableCreateStatement {
    let mut table = Table::create();
    table.table(name);
    for column in columns {
        table.col(column);
    }
    for (column, target, on_delete) in references {
        table.foreign_key(
            ForeignKey::create()
                .name(format!("fk_{name}_{column}"))
                .from(name, *column)
                .to(*target, "id")
                .on_delete(*on_delete),
        );
    }
    table
}

fn with_key(mut table: TableCreateStatement, columns: &[&'static str]) -> TableCreateStatement {
    let mut key = Index::create();
    for column in columns {
        key.col(*column);
    }
    table.primary_key(&mut key);
    table
}

fn index(table: &'static str, columns: &[&'static str]) -> IndexCreateStatement {
    let mut index = Index::create();
    index.name(format!("ix_{table}_{}", columns.join("_"))).table(table);
    for column in columns {
        index.col(*column);
    }
    index
}

fn empty_text(name: &'static str) -> ColumnDef {
    text(name).default("").take()
}

fn flag(name: &'static str, default: bool) -> ColumnDef {
    boolean(name).default(default).take()
}

fn count(name: &'static str) -> ColumnDef {
    big_integer(name).default(0).take()
}

fn number(name: &'static str, default: i32) -> ColumnDef {
    integer(name).default(default).take()
}

fn now(name: &'static str) -> ColumnDef {
    timestamp_with_time_zone_default_now(name)
}

fn time_null(name: &'static str) -> ColumnDef {
    timestamp_with_time_zone_null(name)
}

fn json_list(name: &'static str) -> ColumnDef {
    json_binary(name).default("[]").take()
}

fn limits() -> [ColumnDef; 3] {
    [number("total_cap", 0), number("session_cap", 0), number("block_seconds", 0)]
}

fn accounts() -> Vec<TableCreateStatement> {
    vec![
        table("accounts", vec![big_pk_auto("id"), text("kind"), text("name")], &[]),
        table(
            "users",
            vec![
                big_pk_auto("id"),
                // Unique without regard to case, see below.
                text("username"),
                text("name"),
                text("email"),
                text_null("password_hash"),
                big_integer_null("default_account_id"),
                empty_text("comments"),
                flag("active", true),
                now("created_at"),
                time_null("last_login_at"),
            ],
            &[("default_account_id", "accounts", SET_NULL)],
        ),
        with_key(
            table(
                "account_users",
                vec![
                    big_integer("account_id"),
                    big_integer("user_id"),
                    json_list("permissions"),
                    now("linked_at"),
                ],
                &[("account_id", "accounts", CASCADE), ("user_id", "users", CASCADE)],
            ),
            &["account_id", "user_id"],
        ),
        with_key(table("settings", vec![text("name"), json_binary("value")], &[]), &["name"]),
        with_key(
            table(
                "account_preferences",
                vec![big_integer("account_id"), text("name"), json_binary("value")],
                &[("account_id", "accounts", CASCADE)],
            ),
            &["account_id", "name"],
        ),
    ]
}

fn inventory() -> Vec<TableCreateStatement> {
    let mut campaign = vec![
        big_pk_auto("id"),
        big_integer("advertiser_id"),
        text("name"),
        text("status"),
        small_integer("priority"),
        number("weight", 1),
        big_integer_null("target_impressions"),
        big_integer_null("target_clicks"),
        big_integer_null("target_conversions"),
        big_integer_null("daily_impressions"),
        big_integer_null("daily_clicks"),
        big_integer_null("daily_conversions"),
        decimal_len_null("revenue", 12, 4),
        text_null("revenue_type"),
        double("ecpm").default(0.0).take(),
        time_null("starts_at"),
        time_null("ends_at"),
        flag("show_capped_without_cookie", false),
        flag("companion", false),
        flag("anonymous", false),
        number("view_window", 0),
        number("click_window", 0),
        empty_text("comments"),
        now("updated_at"),
    ];
    campaign.extend(limits());

    let mut banner = vec![
        big_pk_auto("id"),
        big_integer("campaign_id"),
        text("kind"),
        text("name"),
        text("status"),
        number("weight", 1),
        number("width", 0),
        number("height", 0),
        empty_text("file"),
        empty_text("image_url"),
        empty_text("html"),
        empty_text("ad_server"),
        empty_text("click_url"),
        empty_text("target"),
        empty_text("alt"),
        empty_text("body"),
        empty_text("keywords"),
        empty_text("prepend"),
        empty_text("append"),
        flag("iframe_friendly", true),
        json_list("rules"),
        time_null("rules_changed_at"),
        json_binary_null("video"),
        double("direct_priority").default(0.0).take(),
        empty_text("comments"),
        now("updated_at"),
    ];
    banner.extend(limits());

    let mut zone = vec![
        big_pk_auto("id"),
        big_integer("website_id"),
        text("name"),
        empty_text("description"),
        text("kind"),
        integer_null("width"),
        integer_null("height"),
        big_integer_null("chain_zone_id"),
        empty_text("prepend"),
        empty_text("append"),
        flag("append_always", false),
        flag("show_capped_without_cookie", false),
        empty_text("comments"),
        now("updated_at"),
    ];
    zone.extend(limits());

    vec![
        table(
            "managers",
            vec![
                big_pk_auto("id"),
                big_integer_uniq("account_id"),
                text("name"),
                text("status"),
                empty_text("contact"),
                empty_text("email"),
                empty_text("logout_url"),
                now("updated_at"),
            ],
            &[("account_id", "accounts", CASCADE)],
        ),
        table(
            "advertisers",
            vec![
                big_pk_auto("id"),
                big_integer("manager_id"),
                big_integer_uniq("account_id"),
                text("name"),
                empty_text("contact"),
                empty_text("email"),
                flag("report", false),
                number("report_interval", 7),
                date_null("report_last_date"),
                flag("report_status_changes", false),
                flag("one_campaign_per_page", false),
                empty_text("comments"),
                now("updated_at"),
            ],
            &[("manager_id", "managers", CASCADE), ("account_id", "accounts", CASCADE)],
        ),
        table("campaigns", campaign, &[("advertiser_id", "advertisers", CASCADE)]),
        with_key(table("uploads", vec![text("path"), time_null("unused_since")], &[]), &["path"]),
        table("banners", banner, &[("campaign_id", "campaigns", CASCADE)]),
        table(
            "websites",
            vec![
                big_pk_auto("id"),
                big_integer("manager_id"),
                big_integer_uniq("account_id"),
                text("name"),
                empty_text("url"),
                empty_text("contact"),
                empty_text("email"),
                empty_text("comments"),
                now("updated_at"),
            ],
            &[("manager_id", "managers", CASCADE), ("account_id", "accounts", CASCADE)],
        ),
        table(
            "zones",
            zone,
            &[("website_id", "websites", CASCADE), ("chain_zone_id", "zones", SET_NULL)],
        ),
        with_key(
            table(
                "campaign_zones",
                vec![big_integer("campaign_id"), big_integer("zone_id")],
                &[("campaign_id", "campaigns", CASCADE), ("zone_id", "zones", CASCADE)],
            ),
            &["campaign_id", "zone_id"],
        ),
        with_key(
            table(
                "banner_zones",
                vec![
                    big_integer("banner_id"),
                    big_integer("zone_id"),
                    double("priority").default(0.0).take(),
                    double("priority_factor").default(1.0).take(),
                    flag("to_be_delivered", true),
                ],
                &[("banner_id", "banners", CASCADE), ("zone_id", "zones", CASCADE)],
            ),
            &["banner_id", "zone_id"],
        ),
        table(
            "rule_sets",
            vec![
                big_pk_auto("id"),
                big_integer("manager_id"),
                big_integer_null("website_id"),
                text("name"),
                empty_text("description"),
                empty_text("comments"),
                json_list("rules"),
                time_null("rules_changed_at"),
                now("updated_at"),
            ],
            &[("manager_id", "managers", CASCADE), ("website_id", "websites", CASCADE)],
        ),
    ]
}

fn tracking() -> Vec<TableCreateStatement> {
    vec![
        table(
            "trackers",
            vec![
                big_pk_auto("id"),
                big_integer("advertiser_id"),
                text("name"),
                empty_text("description"),
                text("status"),
                text("kind"),
                number("view_window", 0),
                number("click_window", 0),
                flag("link_campaigns", false),
                text("variable_method"),
                now("updated_at"),
            ],
            &[("advertiser_id", "advertisers", CASCADE)],
        ),
        table(
            "tracker_append_codes",
            vec![
                big_pk_auto("id"),
                big_integer("tracker_id"),
                number("position", 0),
                text("code"),
                flag("paused", false),
            ],
            &[("tracker_id", "trackers", CASCADE)],
        ),
        with_key(
            table(
                "campaign_trackers",
                vec![big_integer("campaign_id"), big_integer("tracker_id"), text("status")],
                &[("campaign_id", "campaigns", CASCADE), ("tracker_id", "trackers", CASCADE)],
            ),
            &["campaign_id", "tracker_id"],
        ),
        table(
            "tracker_variables",
            vec![
                big_pk_auto("id"),
                big_integer("tracker_id"),
                text("name"),
                empty_text("description"),
                text("data_type"),
                text_null("purpose"),
                flag("reject_if_empty", false),
                flag("is_unique", false),
                number("unique_window", 0),
                empty_text("code"),
                flag("hidden", false),
            ],
            &[("tracker_id", "trackers", CASCADE)],
        ),
        with_key(
            table(
                "variable_websites",
                vec![big_integer("variable_id"), big_integer("website_id"), boolean("visible")],
                &[
                    ("variable_id", "tracker_variables", CASCADE),
                    ("website_id", "websites", CASCADE),
                ],
            ),
            &["variable_id", "website_id"],
        ),
        table(
            "conversions",
            vec![
                big_pk_auto("id"),
                // Set by the delivery server, so that a retry cannot store a conversion twice.
                uuid_uniq("key"),
                big_integer("tracker_id"),
                big_integer("campaign_id"),
                big_integer("banner_id"),
                big_integer("zone_id"),
                timestamp_with_time_zone("converted_at"),
                timestamp_with_time_zone("action_at"),
                text("action"),
                integer("window_seconds"),
                text("status"),
                empty_text("comment"),
                empty_text("ip"),
                // Whether maintenance has checked the conversion, and whether it is part of the
                // statistics. A conversion that is approved later is added by whoever approves it.
                flag("processed", false),
                flag("counted", false),
                // What was added, so that the same can be taken out again.
                decimal_len("counted_value", 18, 4).default(0).take(),
                big_integer("counted_items").default(0).take(),
                now("updated_at"),
            ],
            &[("tracker_id", "trackers", CASCADE)],
        ),
        with_key(
            table(
                "conversion_values",
                vec![big_integer("conversion_id"), big_integer("variable_id"), text("value")],
                &[
                    ("conversion_id", "conversions", CASCADE),
                    ("variable_id", "tracker_variables", CASCADE),
                ],
            ),
            &["conversion_id", "variable_id"],
        ),
    ]
}

/// Banner id 0 stands for blank impressions and zone id 0 for direct selection, so statistics
/// have no foreign keys. They also outlive the banners and zones they were counted for. The
/// campaign is the one the banner was in at that time: it has paid for what it got, whatever
/// happens to the banner later.
fn statistics() -> Vec<TableCreateStatement> {
    vec![
        with_key(
            table(
                "ad_stats",
                vec![
                    timestamp_with_time_zone("interval_start"),
                    big_integer("campaign_id"),
                    big_integer("banner_id"),
                    big_integer("zone_id"),
                    count("requests"),
                    count("impressions"),
                    count("clicks"),
                    count("conversions"),
                    decimal_len("basket_value", 18, 4).default(0).take(),
                    count("items"),
                    decimal_len("revenue", 18, 6).default(0).take(),
                    // Whether the revenue covers all the counts. New counts reset it.
                    flag("priced", false),
                    // The price when the interval was completed, for counts that come later.
                    text_null("rate_type"),
                    decimal_len_null("rate", 12, 4),
                ],
                &[],
            ),
            &["interval_start", "banner_id", "zone_id", "campaign_id"],
        ),
        with_key(
            table(
                "video_stats",
                vec![
                    timestamp_with_time_zone("interval_start"),
                    big_integer("campaign_id"),
                    big_integer("banner_id"),
                    big_integer("zone_id"),
                    text("event"),
                    count("count"),
                ],
                &[],
            ),
            &["interval_start", "banner_id", "zone_id", "campaign_id", "event"],
        ),
        // Batches of counters already added to the tables above, so that none is added twice.
        with_key(table("stat_batches", vec![uuid("id"), now("applied_at")], &[]), &["id"]),
        table(
            "priority_history",
            vec![
                big_pk_auto("id"),
                timestamp_with_time_zone("interval_start"),
                big_integer("banner_id"),
                big_integer("zone_id"),
                double("required"),
                double("requested"),
                boolean("to_be_delivered"),
                double("priority"),
                double("factor"),
                boolean("factor_limited"),
                double_null("traffic_fraction"),
                timestamp_with_time_zone("created_at"),
                time_null("expired_at"),
            ],
            &[],
        ),
        table(
            "maintenance_runs",
            vec![
                big_pk_auto("id"),
                text("kind"),
                timestamp_with_time_zone("started_at"),
                time_null("ended_at"),
                time_null("updated_to"),
                empty_text("error"),
            ],
            &[],
        ),
    ]
}

fn logs() -> Vec<TableCreateStatement> {
    vec![
        table(
            "audit_log",
            vec![
                big_pk_auto("id"),
                now("at"),
                big_integer_null("user_id"),
                text("username"),
                big_integer("account_id"),
                big_integer_null("advertiser_account_id"),
                big_integer_null("website_account_id"),
                text("action"),
                text("context"),
                big_integer("context_id"),
                big_integer_null("parent_id"),
                json_binary("details"),
            ],
            &[("user_id", "users", SET_NULL)],
        ),
        table(
            "event_log",
            vec![
                big_pk_auto("id"),
                now("at"),
                text("kind"),
                big_integer_null("object_id"),
                empty_text("details"),
            ],
            &[],
        ),
    ]
}

/// Columns that are looked up but are not the start of a primary key.
const INDEXES: &[(&str, &[&str])] = &[
    ("account_users", &["user_id"]),
    ("advertisers", &["manager_id"]),
    ("campaigns", &["advertiser_id"]),
    ("campaigns", &["status"]),
    ("banners", &["campaign_id"]),
    ("websites", &["manager_id"]),
    ("zones", &["website_id"]),
    ("zones", &["chain_zone_id"]),
    ("campaign_zones", &["zone_id"]),
    ("banner_zones", &["zone_id"]),
    ("rule_sets", &["manager_id"]),
    ("trackers", &["advertiser_id"]),
    ("tracker_append_codes", &["tracker_id"]),
    ("campaign_trackers", &["tracker_id"]),
    ("tracker_variables", &["tracker_id"]),
    ("conversions", &["converted_at"]),
    ("conversions", &["tracker_id", "converted_at"]),
    ("conversions", &["campaign_id", "converted_at"]),
    ("conversions", &["banner_id", "converted_at"]),
    ("conversion_values", &["variable_id", "value"]),
    ("ad_stats", &["campaign_id", "interval_start"]),
    ("ad_stats", &["banner_id", "interval_start"]),
    ("ad_stats", &["zone_id", "interval_start"]),
    ("video_stats", &["campaign_id", "interval_start"]),
    ("priority_history", &["banner_id", "zone_id", "interval_start"]),
    ("priority_history", &["interval_start"]),
    ("maintenance_runs", &["kind", "started_at"]),
    ("audit_log", &["account_id", "at"]),
    ("audit_log", &["advertiser_account_id", "at"]),
    ("audit_log", &["website_account_id", "at"]),
    ("audit_log", &["at"]),
    ("audit_log", &["context", "context_id"]),
    ("event_log", &["at"]),
];

fn tables() -> Vec<TableCreateStatement> {
    [accounts(), inventory(), tracking(), statistics(), logs()].concat()
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in tables() {
            manager.create_table(table).await?;
        }
        for (table, columns) in INDEXES {
            manager.create_index(index(table, columns)).await?;
        }
        let usernames = Index::create()
            .name("ux_users_username")
            .table("users")
            .unique()
            .col(Func::lower(Expr::col("username")))
            .to_owned();
        manager.create_index(usernames).await?;
        // Maintenance looks for the few rows that are left to do every time it runs.
        let open = Index::create()
            .name("ix_conversions_open")
            .table("conversions")
            .col("converted_at")
            .cond_where(Expr::col("processed").eq(false))
            .to_owned();
        manager.create_index(open).await?;
        let unpriced = Index::create()
            .name("ix_ad_stats_unpriced")
            .table("ad_stats")
            .col("interval_start")
            .cond_where(Expr::col("priced").eq(false))
            .to_owned();
        manager.create_index(unpriced).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in tables().into_iter().rev() {
            let name = table.get_table_name().expect("every table has a name").clone();
            manager.drop_table(Table::drop().table(name).to_owned()).await?;
        }
        Ok(())
    }
}
