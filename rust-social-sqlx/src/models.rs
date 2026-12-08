use jiff::Timestamp;
use rust_social_core::User;
use rust_social_core::responses::{PostEngagement, comment_response, post_response};
use serde_json::Value;
use time::OffsetDateTime;

#[derive(sqlx::FromRow)]
pub struct UserRow {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
    pub display_name: String,
    pub bio: String,
    pub avatar_url: Option<String>,
    pub created_at: OffsetDateTime,
}

impl From<UserRow> for User {
    fn from(row: UserRow) -> Self {
        Self {
            id: row.id,
            username: row.username,
            password_hash: row.password_hash,
            display_name: row.display_name,
            bio: row.bio,
            avatar_url: row.avatar_url,
            created_at: timestamp_from_sqlx(row.created_at),
        }
    }
}

#[derive(sqlx::FromRow)]
pub struct Post {
    pub id: i64,
    pub author_id: i64,
    pub body: String,
    pub created_at: OffsetDateTime,
}

impl Post {
    pub fn response(&self, author: &User, engagement: PostEngagement) -> Value {
        post_response(
            self.id,
            &self.body,
            timestamp_from_sqlx(self.created_at),
            author,
            engagement,
        )
    }
}

#[derive(sqlx::FromRow)]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub author_id: i64,
    pub body: String,
    pub created_at: OffsetDateTime,
}

impl Comment {
    pub fn response(&self, author: &User) -> Value {
        comment_response(
            self.id,
            self.post_id,
            &self.body,
            timestamp_from_sqlx(self.created_at),
            author,
        )
    }
}

pub fn timestamp(value: OffsetDateTime) -> String {
    rust_social_core::timestamp(timestamp_from_sqlx(value))
}

pub fn timestamp_from_sqlx(value: OffsetDateTime) -> Timestamp {
    Timestamp::from_nanosecond(value.unix_timestamp_nanos())
        .expect("database timestamp is in the supported year range")
}

pub fn sqlx_timestamp(value: Timestamp) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(value.as_nanosecond())
        .expect("cursor timestamp is in the supported year range")
}
