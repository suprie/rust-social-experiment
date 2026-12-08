use std::collections::{HashMap, HashSet};
use std::time::Instant;

use jiff::Timestamp;
use laravel::db;
use laravel::model;
use serde_json::{Value, json};

use rust_social_core::diagnostics::record;
use rust_social_core::responses::PostEngagement;
use rust_social_core::{
    Feed, FollowList, Page, RelationshipChange, Result, Store, StoreError, TransactionMode, User,
    timestamp,
};

use crate::models::{Comment, Post, User as UserRow};

pub fn install_diagnostics() {
    db::listen(|query| {
        record(|stats| {
            stats.queries += 1;
            if query.sql == "BEGIN" {
                stats.begin_duration = query.elapsed.into();
            }
        });
    });
}

pub async fn transaction<T, E>(
    mode: TransactionMode,
    operation: impl AsyncFnOnce(&mut OrmStore) -> std::result::Result<T, E>,
) -> std::result::Result<T, E>
where
    E: From<StoreError>,
{
    let start = Instant::now();
    let mut tx = db::begin().await.map_err(StoreError::from)?;
    let elapsed = start.elapsed();
    record(|stats| stats.pool_wait = elapsed.saturating_sub(stats.begin_duration));
    if let Some(statement) = mode.setup_statement() {
        tx.query(statement)
            .statement()
            .await
            .map_err(StoreError::from)?;
    }
    let result = tx
        .scope(async |_| Ok(operation(&mut OrmStore(())).await))
        .await
        .map_err(StoreError::from)?;
    match result {
        Ok(value) => {
            tx.commit().await.map_err(StoreError::from)?;
            Ok(value)
        }
        Err(error) => {
            if let Err(rollback_error) = tx.rollback().await {
                laravel::report(rollback_error);
            }
            Err(error)
        }
    }
}

#[derive(db::FromRow)]
struct FollowRow {
    peer_id: i64,
    created_at: Timestamp,
}

#[derive(db::FromRow)]
struct DeliveryRow {
    post_id: i64,
    created_at: Timestamp,
}

#[derive(db::FromRow)]
struct CountRow {
    post_id: i64,
    total: i64,
}

async fn authors(ids: impl Iterator<Item = i64>) -> Result<HashMap<i64, User>> {
    let ids: HashSet<_> = ids.collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = UserRow::query()
        .filter(UserRow::id.is_in(ids))
        .get()
        .await?;
    Ok(rows.into_iter().map(|row| (row.id, row.into())).collect())
}

async fn counts(table: &str, ids: &[i64]) -> Result<HashMap<i64, u64>> {
    let rows = db::table(table)
        .select(("post_id", db::raw!("count(*)").alias("total")))
        .filter(db::col("post_id").is_in(ids))
        .group_by(["post_id"])
        .get::<CountRow>()
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.post_id, row.total as u64))
        .collect())
}

async fn post_responses(posts: Vec<Post>, viewer: i64) -> Result<Vec<Value>> {
    if posts.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<_> = posts.iter().map(|post| post.id).collect();
    let people = authors(posts.iter().map(|post| post.author_id)).await?;
    let likes = counts("likes", &ids).await?;
    let comments = counts("comments", &ids).await?;
    let liked: HashSet<i64> = db::table("likes")
        .filter(db::col("user_id").eq(viewer) & db::col("post_id").is_in(&ids))
        .pluck("post_id")
        .await?
        .into_iter()
        .collect();
    posts
        .into_iter()
        .map(|post| {
            let author = people.get(&post.author_id).ok_or(StoreError::Internal)?;
            Ok(post.response(
                author,
                PostEngagement {
                    likes_count: likes.get(&post.id).copied().unwrap_or(0),
                    comments_count: comments.get(&post.id).copied().unwrap_or(0),
                    viewer_has_liked: liked.contains(&post.id),
                },
            ))
        })
        .collect()
}

async fn delivered_posts(page: Page, viewer: i64) -> Result<Value> {
    let mut query = db::table("feed_deliveries")
        .select(["post_id", "created_at"])
        .filter(db::col("recipient_id").eq(viewer));
    if let Some((time, id)) = page.after {
        query = query.filter(db::raw!("(created_at, post_id) < ({time}, {id})"));
    }
    let mut deliveries = query
        .order_by(db::col("created_at").desc())
        .order_by(db::col("post_id").desc())
        .limit(page.fetch())
        .get::<DeliveryRow>()
        .await?;
    let cursor = page.trim(&mut deliveries, |row| (row.created_at, row.post_id));
    let mut posts: HashMap<_, _> = Post::query()
        .filter(Post::id.is_in(deliveries.iter().map(|row| row.post_id).collect::<Vec<_>>()))
        .get()
        .await?
        .into_iter()
        .map(|post| (post.id, post))
        .collect();
    let posts = deliveries
        .into_iter()
        .map(|row| posts.remove(&row.post_id).ok_or(StoreError::Internal))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"items": post_responses(posts, viewer).await?, "next_cursor": cursor}))
}

async fn lock_post(id: i64) -> Result<Post> {
    Post::query()
        .filter(Post::id.eq(id))
        .shared_lock()
        .first()
        .await?
        .ok_or(StoreError::NotFound)
}

async fn lock_author(feed: Feed, author: i64) -> Result<()> {
    if feed == Feed::Write {
        // One author lock orders publish, deletion, and edge changes before they read recipient state.
        let key = -author;
        db::query!("SELECT pg_advisory_xact_lock({key})")
            .select()
            .await?;
    }
    Ok(())
}

pub struct OrmStore(());

impl Store for OrmStore {
    async fn user(&mut self, id: i64) -> Result<User> {
        UserRow::query()
            .filter(UserRow::id.eq(id))
            .first()
            .await?
            .map(User::from)
            .ok_or(StoreError::NotFound)
    }

    async fn login_user(&mut self, username: &str) -> Result<Option<User>> {
        Ok(UserRow::query()
            .filter(UserRow::username.eq(username.to_owned()))
            .first()
            .await?
            .map(User::from))
    }

    async fn get_post(&mut self, id: i64, viewer: i64) -> Result<Value> {
        let post = Post::query()
            .filter(Post::id.eq(id))
            .first()
            .await?
            .ok_or(StoreError::NotFound)?;
        post_responses(vec![post], viewer)
            .await?
            .pop()
            .ok_or(StoreError::Internal)
    }

    async fn posts(
        &mut self,
        page: Page,
        viewer: i64,
        author: Option<i64>,
        feed: Feed,
    ) -> Result<Value> {
        if author.is_none() && feed == Feed::Write {
            return delivered_posts(page, viewer).await;
        }
        let mut query = Post::query();
        if let Some(id) = author {
            self.user(id).await?;
            query = query.filter(Post::author_id.eq(id));
        } else {
            let following = db::table("follows")
                .select(["followee_id"])
                .filter(db::col("follower_id").eq(viewer));
            let own = db::table("users")
                .select(["id"])
                .filter(db::col("id").eq(viewer));
            query = query.filter(db::col("posts.author_id").is_in(db::union_all([own, following])));
        }
        if let Some((time, id)) = page.after {
            query = query.filter(db::raw!("(posts.created_at, posts.id) < ({time}, {id})"));
        }
        let mut rows = query
            .order_by(Post::created_at.desc())
            .order_by(Post::id.desc())
            .limit(page.fetch())
            .get()
            .await?;
        let cursor = page.trim(&mut rows, |post| (post.created_at, post.id));
        Ok(json!({"items": post_responses(rows, viewer).await?, "next_cursor": cursor}))
    }

    async fn follows(&mut self, page: Page, user_id: i64, list: FollowList) -> Result<Value> {
        self.user(user_id).await?;
        let (subject, peer) = match list {
            FollowList::Followers => ("followee_id", "follower_id"),
            FollowList::Following => ("follower_id", "followee_id"),
        };
        let mut query = db::table("follows")
            .select(("created_at", db::col(peer).alias("peer_id")))
            .filter(db::col(subject).eq(user_id));
        if let Some((time, id)) = page.after {
            let predicate = match list {
                FollowList::Followers => db::raw!("(created_at, follower_id) < ({time}, {id})"),
                FollowList::Following => db::raw!("(created_at, followee_id) < ({time}, {id})"),
            };
            query = query.filter(predicate);
        }
        let mut rows = query
            .order_by(db::col("created_at").desc())
            .order_by(db::col(peer).desc())
            .limit(page.fetch())
            .get::<FollowRow>()
            .await?;
        let cursor = page.trim(&mut rows, |row| (row.created_at, row.peer_id));
        let people = authors(rows.iter().map(|row| row.peer_id)).await?;
        let items = rows
            .into_iter()
            .map(|row| {
                let user = people.get(&row.peer_id).ok_or(StoreError::Internal)?;
                Ok(json!({"user": user.summary(), "followed_at": timestamp(row.created_at)}))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"items": items, "next_cursor": cursor}))
    }

    async fn comments(&mut self, page: Page, post_id: i64) -> Result<Value> {
        if !Post::query().filter(Post::id.eq(post_id)).exists().await? {
            return Err(StoreError::NotFound);
        }
        let mut query = Comment::query().filter(Comment::post_id.eq(post_id));
        if let Some((time, id)) = page.after {
            query = query.filter(db::raw!(
                "(comments.created_at, comments.id) < ({time}, {id})"
            ));
        }
        let mut rows = query
            .order_by(Comment::created_at.desc())
            .order_by(Comment::id.desc())
            .limit(page.fetch())
            .get()
            .await?;
        let cursor = page.trim(&mut rows, |row| (row.created_at, row.id));
        let people = authors(rows.iter().map(|row| row.author_id)).await?;
        let items = rows
            .into_iter()
            .map(|row| {
                let author = people.get(&row.author_id).ok_or(StoreError::Internal)?;
                Ok(row.response(author))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"items": items, "next_cursor": cursor}))
    }

    async fn change_follow(
        &mut self,
        feed: Feed,
        viewer: i64,
        target: i64,
        change: RelationshipChange,
    ) -> Result<()> {
        if change == RelationshipChange::Add && viewer == target {
            return Err(StoreError::SelfFollow);
        }
        lock_author(feed, target).await?;
        UserRow::query()
            .filter(UserRow::id.eq(target))
            .shared_lock()
            .first()
            .await?
            .ok_or(StoreError::NotFound)?;
        let edges = db::table("follows");
        if change == RelationshipChange::Add {
            let inserted = edges
                .insert_or_ignore(db::values! { follower_id: viewer, followee_id: target })
                .await?;
            if feed == Feed::Write && inserted > 0 {
                let posts = db::table("posts")
                    .select((
                        db::raw!("{viewer}::bigint"),
                        "id",
                        "author_id",
                        "created_at",
                    ))
                    .filter(db::col("author_id").eq(target));
                db::table("feed_deliveries")
                    .insert_using(
                        ["recipient_id", "post_id", "author_id", "created_at"],
                        posts,
                    )
                    .await?;
            }
        } else {
            let removed = edges
                .filter(db::col("follower_id").eq(viewer) & db::col("followee_id").eq(target))
                .delete()
                .await?;
            if feed == Feed::Write && removed > 0 {
                db::table("feed_deliveries")
                    .filter(db::col("recipient_id").eq(viewer) & db::col("author_id").eq(target))
                    .delete()
                    .await?;
            }
        }
        Ok(())
    }

    async fn create_post(
        &mut self,
        feed: Feed,
        author: User,
        body: String,
    ) -> Result<(i64, Value)> {
        let author_id = author.id;
        lock_author(feed, author_id).await?;
        let post = model::create!(Post { author_id, body }).await?;
        if feed == Feed::Write {
            let post_id = post.id;
            let created_at = post.created_at;
            let followers = db::table("follows")
                .select((
                    "follower_id",
                    db::raw!("{post_id}::bigint"),
                    db::raw!("{author_id}::bigint"),
                    db::raw!("{created_at}::timestamptz"),
                ))
                .filter(db::col("followee_id").eq(author_id));
            let own = db::table("posts")
                .select(["author_id", "id", "author_id", "created_at"])
                .filter(db::col("id").eq(post_id));
            let rows = db::table("feed_deliveries")
                .insert_using(
                    ["recipient_id", "post_id", "author_id", "created_at"],
                    db::union_all([own, followers]),
                )
                .await?;
            record(|stats| stats.deliveries = rows);
        }
        Ok((post.id, post.response(&author, PostEngagement::default())))
    }

    async fn delete_post(&mut self, feed: Feed, viewer: i64, id: i64) -> Result<()> {
        lock_author(feed, viewer).await?;
        let post = Post::query()
            .filter(Post::id.eq(id))
            .lock_for_update()
            .first()
            .await?
            .ok_or(StoreError::NotFound)?;
        if post.author_id != viewer {
            return Err(StoreError::Forbidden);
        }
        post.delete().await?;
        Ok(())
    }

    async fn change_like(
        &mut self,
        viewer: i64,
        post_id: i64,
        change: RelationshipChange,
    ) -> Result<()> {
        lock_post(post_id).await?;
        let likes = db::table("likes");
        if change == RelationshipChange::Add {
            likes
                .insert_or_ignore(db::values! { post_id: post_id, user_id: viewer })
                .await?;
        } else {
            likes
                .filter(db::col("post_id").eq(post_id) & db::col("user_id").eq(viewer))
                .delete()
                .await?;
        }
        Ok(())
    }

    async fn create_comment(&mut self, author: User, post_id: i64, body: String) -> Result<Value> {
        lock_post(post_id).await?;
        let author_id = author.id;
        let comment = model::create!(Comment {
            post_id,
            author_id,
            body
        })
        .await?;
        Ok(comment.response(&author))
    }

    async fn delete_comment(&mut self, viewer: i64, id: i64) -> Result<()> {
        let comment = Comment::query()
            .filter(Comment::id.eq(id))
            .lock_for_update()
            .first()
            .await?
            .ok_or(StoreError::NotFound)?;
        if comment.author_id != viewer {
            return Err(StoreError::Forbidden);
        }
        comment.delete().await?;
        Ok(())
    }
}
