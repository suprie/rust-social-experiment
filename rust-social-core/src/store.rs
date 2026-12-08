use std::future::Future;

use serde_json::Value;

use crate::{Feed, FollowList, Page, RelationshipChange, User};

pub type DatabaseError = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug)]
pub enum StoreError {
    Forbidden,
    NotFound,
    SelfFollow,
    Internal,
    Database(DatabaseError),
}

impl<E: Into<DatabaseError>> From<E> for StoreError {
    fn from(error: E) -> Self {
        Self::Database(error.into())
    }
}

// A store is borrowed for the duration of a single database transaction.
pub trait Store: Send {
    fn user(&mut self, id: i64) -> impl Future<Output = Result<User>> + Send;
    fn login_user(&mut self, username: &str) -> impl Future<Output = Result<Option<User>>> + Send;

    fn get_post(&mut self, id: i64, viewer: i64) -> impl Future<Output = Result<Value>> + Send;
    fn posts(
        &mut self,
        page: Page,
        viewer: i64,
        author: Option<i64>,
        feed: Feed,
    ) -> impl Future<Output = Result<Value>> + Send;
    fn follows(
        &mut self,
        page: Page,
        user_id: i64,
        list: FollowList,
    ) -> impl Future<Output = Result<Value>> + Send;
    fn comments(&mut self, page: Page, post_id: i64) -> impl Future<Output = Result<Value>> + Send;

    fn change_follow(
        &mut self,
        feed: Feed,
        viewer: i64,
        target: i64,
        change: RelationshipChange,
    ) -> impl Future<Output = Result<()>> + Send;
    fn create_post(
        &mut self,
        feed: Feed,
        author: User,
        body: String,
    ) -> impl Future<Output = Result<(i64, Value)>> + Send;
    fn delete_post(
        &mut self,
        feed: Feed,
        viewer: i64,
        id: i64,
    ) -> impl Future<Output = Result<()>> + Send;
    fn change_like(
        &mut self,
        viewer: i64,
        post_id: i64,
        change: RelationshipChange,
    ) -> impl Future<Output = Result<()>> + Send;
    fn create_comment(
        &mut self,
        author: User,
        post_id: i64,
        body: String,
    ) -> impl Future<Output = Result<Value>> + Send;
    fn delete_comment(&mut self, viewer: i64, id: i64) -> impl Future<Output = Result<()>> + Send;
}
