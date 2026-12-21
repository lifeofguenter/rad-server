//! Each maintenance run closes the priorities that are still open, which are few among the rows of
//! the last days.

use sea_orm_migration::prelude::*;

const NAME: &str = "ix_priority_history_open";

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let open = Index::create()
            .name(NAME)
            .table("priority_history")
            .col("id")
            .cond_where(Expr::col("expired_at").is_null())
            .to_owned();
        manager.create_index(open).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_index(Index::drop().name(NAME).table("priority_history").to_owned()).await
    }
}
