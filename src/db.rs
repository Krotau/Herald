//! SeaORM-backed persistence for dashboard users and opaque API keys.
//!
//! Usage example:
//! - Local development uses SQLite by default via `DATABASE_URL`.
//! - Production can point `DATABASE_URL` at Postgres without changing code.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sea_orm::sea_query::TableCreateStatement;
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database as SeaDatabase, DatabaseConnection, DbErr, Schema,
};
use serde::Serialize;

#[derive(Clone)]
pub(crate) struct Database {
    conn: DatabaseConnection,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct UserRecord {
    pub(crate) id: i64,
    pub(crate) username: String,
    pub(crate) created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ApiKeyRecord {
    pub(crate) id: i64,
    pub(crate) user_id: i64,
    pub(crate) username: String,
    pub(crate) key_prefix: String,
    pub(crate) masked_key: String,
    pub(crate) created_at: i64,
    pub(crate) last_used_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct GeneratedApiKey {
    pub(crate) user_id: i64,
    pub(crate) username: String,
    pub(crate) key: String,
    pub(crate) key_prefix: String,
    pub(crate) created_at: i64,
}

impl Database {
    /// Open the configured database and ensure the schema exists.
    ///
    /// Usage example:
    /// - `DATABASE_URL=sqlite://herald.db?mode=rwc`
    /// - `DATABASE_URL=postgres://herald:herald-dev@localhost/herald`
    pub(crate) async fn from_env() -> Result<Self, String> {
        let url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "sqlite://herald.db?mode=rwc".to_string());
        Self::new(url).await
    }

    /// Create a database handle from a connection URL.
    pub(crate) async fn new(url: impl Into<String>) -> Result<Self, String> {
        let url = url.into();
        let mut options = ConnectOptions::new(url.clone());
        options.sqlx_logging(false);
        if url.starts_with("sqlite:") {
            options.max_connections(1);
            options.min_connections(1);
        } else {
            options.max_connections(32);
            options.min_connections(1);
        }
        options.connect_timeout(Duration::from_secs(5));
        options.acquire_timeout(Duration::from_secs(15));
        options.idle_timeout(Duration::from_secs(300));

        let conn = SeaDatabase::connect(options)
            .await
            .map_err(|e| format!("failed to connect database: {e}"))?;

        let db = Self { conn };
        db.init().await?;
        Ok(db)
    }

    pub(crate) fn conn(&self) -> &DatabaseConnection {
        &self.conn
    }

    async fn init(&self) -> Result<(), String> {
        let backend = self.conn.get_database_backend();
        let schema = Schema::new(backend);

        self.create_table(
            schema
                .create_table_from_entity(user::Entity)
                .if_not_exists()
                .to_owned(),
        )
        .await?;
        self.create_table(
            schema
                .create_table_from_entity(api_key::Entity)
                .if_not_exists()
                .to_owned(),
        )
        .await?;
        Ok(())
    }

    async fn create_table(&self, statement: TableCreateStatement) -> Result<(), String> {
        let built = self.conn.get_database_backend().build(&statement);
        self.conn
            .execute(built)
            .await
            .map(|_| ())
            .map_err(map_db_err)
    }
}

pub(crate) fn map_db_err(err: DbErr) -> String {
    format!("database error: {err}")
}

pub(crate) fn map_user(model: user::Model) -> UserRecord {
    UserRecord {
        id: model.id,
        username: model.username,
        created_at: model.created_at,
    }
}

pub(crate) fn map_api_key(model: api_key::Model, owner: user::Model) -> ApiKeyRecord {
    ApiKeyRecord {
        id: model.id,
        user_id: model.user_id,
        username: owner.username,
        masked_key: format!("{}.••••••••••••", model.key_prefix),
        key_prefix: model.key_prefix,
        created_at: model.created_at,
        last_used_at: model.last_used_at,
    }
}

pub(crate) fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before unix epoch")
        .as_secs() as i64
}

pub(crate) fn key_prefix(raw_key: &str) -> Option<&str> {
    let mut parts = raw_key.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some("hrld"), Some(prefix), Some(secret), None)
            if !prefix.is_empty() && !secret.is_empty() =>
        {
            let split_idx = raw_key.rfind('.')?;
            Some(&raw_key[..split_idx])
        }
        _ => None,
    }
}

pub(crate) mod user {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "users")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        #[sea_orm(unique)]
        pub username: String,
        pub created_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(has_one = "super::api_key::Entity")]
        ApiKey,
    }

    impl Related<super::api_key::Entity> for Entity {
        fn to() -> RelationDef {
            Relation::ApiKey.def()
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

pub(crate) mod api_key {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "api_keys")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        #[sea_orm(unique)]
        pub user_id: i64,
        #[sea_orm(unique)]
        pub key_prefix: String,
        #[sea_orm(unique)]
        pub key_hash: String,
        pub created_at: i64,
        pub last_used_at: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(
            belongs_to = "super::user::Entity",
            from = "Column::UserId",
            to = "super::user::Column::Id",
            on_update = "NoAction",
            on_delete = "Cascade"
        )]
        User,
    }

    impl Related<super::user::Entity> for Entity {
        fn to() -> RelationDef {
            Relation::User.def()
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}
