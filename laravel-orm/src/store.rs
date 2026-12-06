use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use laravel::db;
use laravel::model;
use serde_json::{Value, json};

use crate::api::{ApiError, Page, Result};
use crate::models::{self, Comment, Post, PostEngagement, User};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    Read,
    Write,
}

pub enum TransactionMode {
    ReadOnlySnapshot,
    ReadWrite,
}

pub enum FollowList {
    Followers,
    Following,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RelationshipChange {
    Add,
    Remove,
}

#[derive(Clone, Copy, Default)]
pub struct Diagnostics {
    pub queries: u64,
    pub begin_duration: Duration,
    pub pool_wait_estimate: Duration,
    pub deliveries: u64,
}

tokio::task_local! {
    pub static DIAGNOSTICS: Cell<Diagnostics>;
}

fn record(update: impl FnOnce(&mut Diagnostics)) {
    let _ = DIAGNOSTICS.try_with(|diagnostics| {
        let mut current = diagnostics.get();
        update(&mut current);
        diagnostics.set(current);
    });
}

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

pub async fn transaction<T>(
    mode: TransactionMode,
    operation: impl AsyncFnOnce() -> Result<T>,
) -> Result<T> {
    let start = Instant::now();
    let mut tx = db::begin().await?;
    let elapsed = start.elapsed();
    record(|stats| stats.pool_wait_estimate = elapsed.saturating_sub(stats.begin_duration));
    if matches!(mode, TransactionMode::ReadOnlySnapshot) {
        tx.query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .statement()
            .await?;
    }
    let result = tx.scope(async |_| Ok(operation().await)).await?;
    match result {
        Ok(value) => {
            tx.commit().await?;
            Ok(value)
        }
        Err(error) => {
            tx.rollback().await?;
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

pub async fn user(id: i64) -> Result<User> {
    User::query()
        .filter(User::id.eq(id))
        .first()
        .await?
        .ok_or(ApiError::NotFound)
}

pub async fn login_user(username: String) -> Result<Option<User>> {
    Ok(User::query()
        .filter(User::username.eq(username))
        .first()
        .await?)
}

async fn authors(ids: impl Iterator<Item = i64>) -> Result<HashMap<i64, User>> {
    let ids: HashSet<_> = ids.collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = User::query().filter(User::id.is_in(ids)).get().await?;
    Ok(rows.into_iter().map(|row| (row.id, row)).collect())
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
            let author = people.get(&post.author_id).ok_or(ApiError::Internal)?;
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

pub async fn get_post(id: i64, viewer: i64) -> Result<Value> {
    let post = Post::query()
        .filter(Post::id.eq(id))
        .first()
        .await?
        .ok_or(ApiError::NotFound)?;
    post_responses(vec![post], viewer)
        .await?
        .pop()
        .ok_or(ApiError::Internal)
}

pub async fn posts(page: Page, viewer: i64, author: Option<i64>, feed: Feed) -> Result<Value> {
    if author.is_none() && feed == Feed::Write {
        return delivered_posts(page, viewer).await;
    }
    let mut query = Post::query();
    if let Some(id) = author {
        user(id).await?;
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
        .map(|row| posts.remove(&row.post_id).ok_or(ApiError::Internal))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"items": post_responses(posts, viewer).await?, "next_cursor": cursor}))
}

pub async fn follows(page: Page, user_id: i64, list: FollowList) -> Result<Value> {
    user(user_id).await?;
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
            let user = people.get(&row.peer_id).ok_or(ApiError::Internal)?;
            Ok(json!({"user": user.summary(), "followed_at": models::timestamp(row.created_at)}))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"items": items, "next_cursor": cursor}))
}

pub async fn comments(page: Page, post_id: i64) -> Result<Value> {
    if !Post::query().filter(Post::id.eq(post_id)).exists().await? {
        return Err(ApiError::NotFound);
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
            let author = people.get(&row.author_id).ok_or(ApiError::Internal)?;
            Ok(row.response(author))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"items": items, "next_cursor": cursor}))
}

async fn lock_post(id: i64) -> Result<Post> {
    Post::query()
        .filter(Post::id.eq(id))
        .shared_lock()
        .first()
        .await?
        .ok_or(ApiError::NotFound)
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

pub async fn change_follow(
    feed: Feed,
    viewer: i64,
    target: i64,
    change: RelationshipChange,
) -> Result<()> {
    if change == RelationshipChange::Add && viewer == target {
        return Err(ApiError::SelfFollow);
    }
    lock_author(feed, target).await?;
    User::query()
        .filter(User::id.eq(target))
        .shared_lock()
        .first()
        .await?
        .ok_or(ApiError::NotFound)?;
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

pub async fn create_post(feed: Feed, author: User, body: String) -> Result<(i64, Value)> {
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

pub async fn delete_post(feed: Feed, viewer: i64, id: i64) -> Result<()> {
    lock_author(feed, viewer).await?;
    let post = Post::query()
        .filter(Post::id.eq(id))
        .lock_for_update()
        .first()
        .await?
        .ok_or(ApiError::NotFound)?;
    if post.author_id != viewer {
        return Err(ApiError::Forbidden);
    }
    post.delete().await?;
    Ok(())
}

pub async fn change_like(viewer: i64, post_id: i64, change: RelationshipChange) -> Result<()> {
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

pub async fn create_comment(author: User, post_id: i64, body: String) -> Result<Value> {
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

pub async fn delete_comment(viewer: i64, id: i64) -> Result<()> {
    let comment = Comment::query()
        .filter(Comment::id.eq(id))
        .lock_for_update()
        .first()
        .await?
        .ok_or(ApiError::NotFound)?;
    if comment.author_id != viewer {
        return Err(ApiError::Forbidden);
    }
    comment.delete().await?;
    Ok(())
}
