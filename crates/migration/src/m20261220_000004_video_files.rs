//! Videos can be uploaded, next to the image of an overlay. Banners say where theirs comes from.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut column = ColumnDef::new("video_file");
        let column = column.text().not_null().default("");
        manager.alter_table(Table::alter().table("banners").add_column(column).to_owned()).await?;
        // The query builder has no functions for parts of a JSON document.
        let sql = "UPDATE banners SET video = jsonb_set(video, '{source}', CASE \
            WHEN video->>'wrapped_url' <> '' THEN '\"wrapped\"'::jsonb \
            WHEN video->>'file_url' <> '' THEN '\"url\"'::jsonb \
            ELSE '\"none\"'::jsonb END) WHERE video IS NOT NULL";
        manager.get_connection().execute_unprepared(sql).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let sql = "UPDATE banners SET video = video - 'source' WHERE video IS NOT NULL";
        manager.get_connection().execute_unprepared(sql).await?;
        manager
            .alter_table(Table::alter().table("banners").drop_column("video_file").to_owned())
            .await
    }
}
