use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

fn of_user(name: &'static str, columns: Vec<ColumnDef>) -> TableCreateStatement {
    let mut table = Table::create();
    table.table(name);
    for column in columns {
        table.col(column);
    }
    let user = ForeignKey::create()
        .name(format!("fk_{name}_user_id"))
        .from(name, "user_id")
        .to("users", "id")
        .on_delete(ForeignKeyAction::Cascade)
        .to_owned();
    table.foreign_key(&mut user.clone());
    table
}

/// Administrators who were created before this version have no manager to add websites and
/// advertisers to. They get the one that Revive's installer creates, and start there.
async fn add_default_manager(db: &impl ConnectionTrait) -> Result<(), DbErr> {
    let managers = Query::select().column("id").from("managers").limit(1).to_owned();
    if db.query_one(&managers).await?.is_some() {
        return Ok(());
    }
    let administrators = Query::select()
        .columns([("users", "id"), ("users", "email")])
        .column(("accounts", "name"))
        .from("account_users")
        .inner_join(
            "accounts",
            Expr::col(("accounts", "id")).equals(("account_users", "account_id")),
        )
        .inner_join("users", Expr::col(("users", "id")).equals(("account_users", "user_id")))
        .and_where(Expr::col(("accounts", "kind")).eq("admin"))
        .order_by(("users", "id"), Order::Asc)
        .to_owned();
    let administrators = db.query_all(&administrators).await?;
    let Some(first) = administrators.first() else { return Ok(()) };
    let email: String = first.try_get("", "email")?;
    let account = Query::insert()
        .into_table("accounts")
        .columns(["kind", "name"])
        .values_panic(["manager".into(), "Default manager".into()])
        .returning_col("id")
        .to_owned();
    let account = db.query_one(&account).await?;
    let account = account.ok_or_else(|| DbErr::Custom("there is no new account".into()))?;
    let account: i64 = account.try_get("", "id")?;
    let manager = Query::insert()
        .into_table("managers")
        .columns(["account_id", "name", "status", "email"])
        .values_panic([account.into(), "Default manager".into(), "active".into(), email.into()])
        .to_owned();
    db.execute(&manager).await?;
    for administrator in administrators {
        let user: i64 = administrator.try_get("", "id")?;
        let link = Query::insert()
            .into_table("account_users")
            .columns(["account_id", "user_id"])
            .values_panic([account.into(), user.into()])
            .to_owned();
        db.execute(&link).await?;
        let start = Query::update()
            .table("users")
            .value("default_account_id", account)
            .and_where(Expr::col("id").eq(user))
            .to_owned();
        db.execute(&start).await?;
    }
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let users = Table::alter()
            .table("users")
            // What authenticators know a user by. It must not say anything about the person.
            .add_column(uuid("handle").default(Expr::cust("gen_random_uuid()")).unique_key())
            // Goes up with every change of the second factor, which ends all other sessions.
            .add_column(big_integer("factors_version").default(0))
            .to_owned();
        manager.alter_table(users).await?;
        let passkeys = of_user(
            "passkeys",
            vec![
                big_pk_auto("id"),
                big_integer("user_id"),
                binary_uniq("credential_id"),
                text("name"),
                json_binary("credential"),
                timestamp_with_time_zone_default_now("created_at"),
                timestamp_with_time_zone_null("last_used_at"),
            ],
        );
        manager.create_table(passkeys).await?;
        let by_user =
            Index::create().name("ix_passkeys_user_id").table("passkeys").col("user_id").to_owned();
        manager.create_index(by_user).await?;
        let apps = of_user(
            "authenticator_apps",
            vec![
                big_integer("user_id").primary_key().take(),
                // Encrypted with a key made from SECRET.
                binary("secret"),
                // A code works once, and so does every code before it.
                big_integer("last_step"),
                timestamp_with_time_zone_default_now("created_at"),
            ],
        );
        manager.create_table(apps).await?;
        let mut codes = of_user("recovery_codes", vec![big_integer("user_id"), text("digest")]);
        codes.primary_key(Index::create().col("user_id").col("digest"));
        manager.create_table(codes).await?;
        add_default_manager(manager.get_connection()).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in ["recovery_codes", "authenticator_apps", "passkeys"] {
            manager.drop_table(Table::drop().table(table).to_owned()).await?;
        }
        let users = Table::alter()
            .table("users")
            .drop_column("factors_version")
            .drop_column("handle")
            .to_owned();
        manager.alter_table(users).await
    }
}
