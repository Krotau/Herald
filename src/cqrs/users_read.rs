use sea_orm::{EntityTrait, QueryOrder};

use crate::db::{map_db_err, map_user, user, Database, UserRecord};

pub(crate) struct UsersReadHandler;

impl UsersReadHandler {
    pub(crate) async fn list(db: &Database) -> Result<Vec<UserRecord>, String> {
        user::Entity::find()
            .order_by_asc(user::Column::Username)
            .all(db.conn())
            .await
            .map(|rows| rows.into_iter().map(map_user).collect())
            .map_err(map_db_err)
    }
}
