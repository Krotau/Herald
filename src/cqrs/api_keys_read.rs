use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

use crate::db::{api_key, key_prefix, map_api_key, map_db_err, user, ApiKeyRecord, Database};
use crate::secrets::hash_secret;

pub(crate) struct ApiKeysReadHandler;

impl ApiKeysReadHandler {
    pub(crate) async fn list(db: &Database) -> Result<Vec<ApiKeyRecord>, String> {
        api_key::Entity::find()
            .find_also_related(user::Entity)
            .all(db.conn())
            .await
            .map_err(map_db_err)
            .map(|rows| {
                let mut mapped: Vec<ApiKeyRecord> = rows
                    .into_iter()
                    .filter_map(|(key, user)| user.map(|owner| map_api_key(key, owner)))
                    .collect();
                mapped.sort_by(|a, b| a.username.cmp(&b.username));
                mapped
            })
    }

    pub(crate) async fn validate(db: &Database, raw_key: &str) -> Result<bool, String> {
        let key = raw_key.trim();
        let Some(prefix) = key_prefix(key) else {
            return Ok(false);
        };

        let row = api_key::Entity::find()
            .filter(api_key::Column::KeyPrefix.eq(prefix.to_string()))
            .find_also_related(user::Entity)
            .one(db.conn())
            .await
            .map_err(map_db_err)?;

        let Some((key_model, Some(_user_model))) = row else {
            return Ok(false);
        };

        if hash_secret(key) != key_model.key_hash {
            return Ok(false);
        }

        let mut active: api_key::ActiveModel = key_model.into();
        active.last_used_at = Set(Some(crate::db::now_ts()));
        active.update(db.conn()).await.map_err(map_db_err)?;

        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cqrs::api_keys_write::ApiKeysWriteHandler;
    use crate::cqrs::users_write::UsersWriteHandler;

    #[tokio::test]
    async fn validate_generated_key_returns_true() {
        let db = Database::new("sqlite::memory:").await.expect("db");
        let user = UsersWriteHandler::create(&db, "alice").await.expect("user");
        let generated = ApiKeysWriteHandler::generate_for_user(&db, user.id)
            .await
            .expect("key");

        let found = ApiKeysReadHandler::validate(&db, &generated.key)
            .await
            .expect("validate");
        assert!(found);

        let all_keys = ApiKeysReadHandler::list(&db).await.expect("list api keys");
        assert_eq!(all_keys.len(), 1);
        assert_eq!(all_keys[0].user_id, user.id);
    }
}
