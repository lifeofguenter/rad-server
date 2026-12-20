//! What is known about the visitor of a conversion.

use sea_orm_migration::prelude::*;

const COLUMNS: [&str; 5] = ["country", "language", "host", "browser", "os"];

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut table = Table::alter().table("conversions").to_owned();
        for column in COLUMNS {
            table.add_column(ColumnDef::new(column).text().not_null().default(""));
        }
        manager.alter_table(table).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut table = Table::alter().table("conversions").to_owned();
        for column in COLUMNS {
            table.drop_column(column);
        }
        manager.alter_table(table).await
    }
}
