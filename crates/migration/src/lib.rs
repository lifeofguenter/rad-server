//! Database schema migrations.

pub use sea_orm_migration::prelude::*;

mod m20261219_000001_initial;
mod m20261220_000002_second_factor;
mod m20261220_000003_conversion_visitors;
mod m20261220_000004_video_files;
mod m20261221_000005_open_priorities;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261219_000001_initial::Migration),
            Box::new(m20261220_000002_second_factor::Migration),
            Box::new(m20261220_000003_conversion_visitors::Migration),
            Box::new(m20261220_000004_video_files::Migration),
            Box::new(m20261221_000005_open_priorities::Migration),
        ]
    }
}
