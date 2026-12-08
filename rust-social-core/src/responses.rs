use jiff::Timestamp;
use serde_json::{Value, json};

use crate::{User, timestamp};

#[derive(Default)]
pub struct PostEngagement {
    pub likes_count: u64,
    pub comments_count: u64,
    pub viewer_has_liked: bool,
}

pub fn post_response(
    id: i64,
    body: &str,
    created_at: Timestamp,
    author: &User,
    engagement: PostEngagement,
) -> Value {
    json!({
        "id": id.to_string(),
        "author": author.summary(),
        "body": body,
        "created_at": timestamp(created_at),
        "likes_count": engagement.likes_count,
        "comments_count": engagement.comments_count,
        "viewer_has_liked": engagement.viewer_has_liked,
    })
}

pub fn comment_response(
    id: i64,
    post_id: i64,
    body: &str,
    created_at: Timestamp,
    author: &User,
) -> Value {
    json!({
        "id": id.to_string(),
        "post_id": post_id.to_string(),
        "author": author.summary(),
        "body": body,
        "created_at": timestamp(created_at),
    })
}
