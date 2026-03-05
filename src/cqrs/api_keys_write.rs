use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

use crate::db::{api_key, map_db_err, now_ts, user, Database, GeneratedApiKey};
use crate::secrets::{generate_token_hex, hash_secret};

pub(crate) struct ApiKeysWriteHandler;

impl ApiKeysWriteHandler {
    pub(crate) async fn generate_for_user(
        db: &Database,
        user_id: i64,
    ) -> Result<GeneratedApiKey, String> {
        let user = user::Entity::find_by_id(user_id)
            .one(db.conn())
            .await
            .map_err(map_db_err)?
            .ok_or_else(|| "user not found".to_string())?;

        let existing = api_key::Entity::find()
            .filter(api_key::Column::UserId.eq(user_id))
            .one(db.conn())
            .await
            .map_err(map_db_err)?;
        if existing.is_some() {
            return Err("user already has an API key".to_string());
        }

        let key_prefix = format!("hrld.{}", generate_token_hex(6)?);
        let secret = generate_token_hex(24)?;
        let key = format!("{key_prefix}.{secret}");
        let created_at = now_ts();

        api_key::ActiveModel {
            user_id: Set(user_id),
            key_prefix: Set(key_prefix.clone()),
            key_hash: Set(hash_secret(&key)),
            created_at: Set(created_at),
            last_used_at: Set(None),
            ..Default::default()
        }
        .insert(db.conn())
        .await
        .map_err(map_db_err)?;

        Ok(GeneratedApiKey {
            user_id,
            username: user.username,
            key,
            key_prefix,
            created_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cqrs::users_write::UsersWriteHandler;

    #[tokio::test]
    async fn user_can_only_have_one_api_key() {
        let db = Database::new("sqlite::memory:").await.expect("db");
        let user = UsersWriteHandler::create(&db, "bob").await.expect("user");
        let _ = ApiKeysWriteHandler::generate_for_user(&db, user.id)
            .await
            .expect("first key");

        let err = ApiKeysWriteHandler::generate_for_user(&db, user.id)
            .await
            .expect_err("second key should fail");
        assert!(err.contains("already has an API key"));
    }
}
