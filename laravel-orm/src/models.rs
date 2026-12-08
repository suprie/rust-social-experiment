use jiff::Timestamp;
use laravel::model::model;
use rust_social_core::responses::{PostEngagement, comment_response, post_response};
use serde_json::Value;

#[model]
pub struct User {
    pub id: i64,
    pub username: String,
    #[serde(skip)]
    pub password_hash: String,
    pub display_name: String,
    pub bio: String,
    pub avatar_url: Option<String>,
    pub created_at: Timestamp,
}

impl From<User> for rust_social_core::User {
    fn from(row: User) -> Self {
        Self {
            id: row.id,
            username: row.username,
            password_hash: row.password_hash,
            display_name: row.display_name,
            bio: row.bio,
            avatar_url: row.avatar_url,
            created_at: row.created_at,
        }
    }
}

#[model]
pub struct Post {
    pub id: i64,
    pub author_id: i64,
    pub body: String,
    #[default]
    pub created_at: Timestamp,
}

impl Post {
    pub fn response(&self, author: &rust_social_core::User, engagement: PostEngagement) -> Value {
        post_response(self.id, &self.body, self.created_at, author, engagement)
    }
}

#[model]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub author_id: i64,
    pub body: String,
    #[default]
    pub created_at: Timestamp,
}

impl Comment {
    pub fn response(&self, author: &rust_social_core::User) -> Value {
        comment_response(self.id, self.post_id, &self.body, self.created_at, author)
    }
}
