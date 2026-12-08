use jiff::Timestamp;
use serde_json::{Value, json};

pub struct User {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
    pub display_name: String,
    pub bio: String,
    pub avatar_url: Option<String>,
    pub created_at: Timestamp,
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

pub fn timestamp(value: Timestamp) -> String {
    format!("{value:.6}")
}

pub fn parse_id(value: &str) -> Option<i64> {
    if value.starts_with('0') || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<i64>().ok().filter(|id| *id > 0)
}
