use sea_orm::{ActiveModelTrait, Set};

use crate::db::{map_db_err, map_user, now_ts, user, Database, UserRecord};

pub(crate) struct UsersWriteHandler;

impl UsersWriteHandler {
    pub(crate) async fn create(db: &Database, username: &str) -> Result<UserRecord, String> {
        let normalized = username.trim();
        if normalized.is_empty() {
            return Err("username cannot be empty".to_string());
        }

        let model = user::ActiveModel {
            username: Set(normalized.to_string()),
            created_at: Set(now_ts()),
            ..Default::default()
        }
        .insert(db.conn())
        .await
        .map_err(map_db_err)?;

        Ok(map_user(model))
    }
}
