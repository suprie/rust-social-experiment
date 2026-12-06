use jiff::Timestamp;
use serde_json::{Value, json};
use time::OffsetDateTime;

#[derive(sqlx::FromRow)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
    pub display_name: String,
    pub bio: String,
    pub avatar_url: Option<String>,
    pub created_at: OffsetDateTime,
}

impl User {
    pub fn summary(&self) -> Value {
        json!({
            "id": self.id.to_string(),
            "username": self.username,
            "display_name": self.display_name,
            "avatar_url": self.avatar_url,
        })
    }

    pub fn profile(&self) -> Value {
        let mut profile = self.summary();
        profile["bio"] = json!(self.bio);
        profile["created_at"] = json!(timestamp(self.created_at));
        profile
    }
}

#[derive(sqlx::FromRow)]
pub struct Post {
    pub id: i64,
    pub author_id: i64,
    pub body: String,
    pub created_at: OffsetDateTime,
}

#[derive(Default)]
pub struct PostEngagement {
    pub likes_count: u64,
    pub comments_count: u64,
    pub viewer_has_liked: bool,
}

impl Post {
    pub fn response(&self, author: &User, engagement: PostEngagement) -> Value {
        json!({
            "id": self.id.to_string(),
            "author": author.summary(),
            "body": self.body,
            "created_at": timestamp(self.created_at),
            "likes_count": engagement.likes_count,
            "comments_count": engagement.comments_count,
            "viewer_has_liked": engagement.viewer_has_liked,
        })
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
        json!({
            "id": self.id.to_string(),
            "post_id": self.post_id.to_string(),
            "author": author.summary(),
            "body": self.body,
            "created_at": timestamp(self.created_at),
        })
    }
}

pub fn timestamp(value: OffsetDateTime) -> String {
    let utc = Timestamp::from_nanosecond(value.unix_timestamp_nanos())
        .expect("database timestamp is in the supported year range");
    format!("{utc:.6}")
}

pub fn parse_id(value: &str) -> Option<i64> {
    if value.starts_with('0') || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<i64>().ok().filter(|id| *id > 0)
}
