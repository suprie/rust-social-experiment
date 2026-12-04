use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use sqlx::{
    Connection, PgConnection, PgPool, Postgres, QueryBuilder, query, query_as, query_scalar,
};
use time::OffsetDateTime;

use crate::api::{ApiError, Page, Result};
use crate::models::{Comment, Post, User, timestamp};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    Read,
    Write,
}

#[derive(Clone, Copy, Default)]
pub struct Diagnostics {
    pub queries: u64,
    pub pool_wait: Duration,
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

fn record_query() {
    record(|stats| stats.queries += 1);
}

pub fn pool_from_env() -> std::result::Result<PgPool, String> {
    let url = std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL must be set".to_owned())?;
    let max_connections = std::env::var("DB_MAX_CONNECTIONS")
        .unwrap_or_else(|_| "10".to_owned())
        .parse::<u32>()
        .ok()
        .filter(|&count| count > 0)
        .ok_or_else(|| "DB_MAX_CONNECTIONS must be a positive integer".to_owned())?;
    PgPoolOptions::new()
        .max_connections(max_connections)
        .test_before_acquire(false)
        .before_acquire(|connection, metadata| {
            Box::pin(async move {
                if metadata.idle_for > Duration::from_secs(60) {
                    connection.ping().await?;
                }
                Ok(true)
            })
        })
        .connect_lazy(&url)
        .map_err(|error| error.to_string())
}

pub async fn transaction<T>(
    pool: &PgPool,
    read_only: bool,
    operation: impl AsyncFnOnce(&mut Store<'_>) -> Result<T>,
) -> Result<T> {
    let start = Instant::now();
    let mut connection = pool.acquire().await?;
    record(|stats| stats.pool_wait = start.elapsed());
    record_query();
    let mut tx = connection.begin().await?;
    if read_only {
        record_query();
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
    }
    let result = operation(&mut Store {
        connection: &mut tx,
    })
    .await;
    match result {
        Ok(value) => {
            record_query();
            tx.commit().await?;
            Ok(value)
        }
        Err(error) => {
            record_query();
            if let Err(rollback_error) = tx.rollback().await {
                eprintln!("transaction rollback failed: {rollback_error}");
            }
            Err(error)
        }
    }
}

#[derive(sqlx::FromRow)]
struct FollowRow {
    peer_id: i64,
    created_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct DeliveryRow {
    post_id: i64,
    created_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct CountRow {
    post_id: i64,
    total: i64,
}

// Each page starts with a WHERE clause. The ordering column comes from the store's SQL.
fn paginate(query: &mut QueryBuilder<Postgres>, page: &Page, key: &'static str) {
    if let Some((time, id)) = page.after {
        query
            .push(" AND (created_at, ")
            .push(key)
            .push(") < (")
            .push_bind(time)
            .push(", ")
            .push_bind(id)
            .push(")");
    }
    query
        .push(" ORDER BY created_at DESC, ")
        .push(key)
        .push(" DESC LIMIT ")
        .push_bind(page.fetch());
}

pub struct Store<'a> {
    connection: &'a mut PgConnection,
}

impl Store<'_> {
    fn executor(&mut self) -> &mut PgConnection {
        record_query();
        self.connection
    }

    pub async fn user(&mut self, id: i64) -> Result<User> {
        query_as("SELECT id, username, password_hash, display_name, bio, avatar_url, created_at FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(self.executor())
            .await?
            .ok_or(ApiError::NotFound)
    }

    pub async fn login_user(&mut self, username: &str) -> Result<Option<User>> {
        Ok(query_as("SELECT id, username, password_hash, display_name, bio, avatar_url, created_at FROM users WHERE username = $1")
            .bind(username)
            .fetch_optional(self.executor())
            .await?)
    }

    async fn authors(&mut self, ids: impl Iterator<Item = i64>) -> Result<HashMap<i64, User>> {
        let ids: HashSet<_> = ids.collect();
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let ids: Vec<_> = ids.into_iter().collect();
        let rows = query_as::<_, User>(
            "SELECT id, username, password_hash, display_name, bio, avatar_url, created_at FROM users WHERE id = ANY($1)",
        )
        .bind(ids)
        .fetch_all(self.executor())
        .await?;
        Ok(rows.into_iter().map(|row| (row.id, row)).collect())
    }

    async fn counts(&mut self, sql: &'static str, ids: &[i64]) -> Result<HashMap<i64, u64>> {
        let rows = query_as::<_, CountRow>(sql)
            .bind(ids)
            .fetch_all(self.executor())
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| (row.post_id, row.total as u64))
            .collect())
    }

    async fn post_responses(&mut self, posts: Vec<Post>, viewer: i64) -> Result<Vec<Value>> {
        if posts.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<_> = posts.iter().map(|post| post.id).collect();
        let people = self
            .authors(posts.iter().map(|post| post.author_id))
            .await?;
        let likes = self
            .counts(
                "SELECT post_id, count(*) AS total FROM likes WHERE post_id = ANY($1) GROUP BY post_id",
                &ids,
            )
            .await?;
        let comments = self
            .counts(
                "SELECT post_id, count(*) AS total FROM comments WHERE post_id = ANY($1) GROUP BY post_id",
                &ids,
            )
            .await?;
        let liked: HashSet<i64> =
            query_scalar("SELECT post_id FROM likes WHERE user_id = $1 AND post_id = ANY($2)")
                .bind(viewer)
                .bind(&ids)
                .fetch_all(self.executor())
                .await?
                .into_iter()
                .collect();
        posts
            .into_iter()
            .map(|post| {
                let author = people.get(&post.author_id).ok_or(ApiError::Internal)?;
                Ok(post.response(
                    author,
                    likes.get(&post.id).copied().unwrap_or(0),
                    comments.get(&post.id).copied().unwrap_or(0),
                    liked.contains(&post.id),
                ))
            })
            .collect()
    }

    pub async fn get_post(&mut self, id: i64, viewer: i64) -> Result<Value> {
        let post = query_as("SELECT id, author_id, body, created_at FROM posts WHERE id = $1")
            .bind(id)
            .fetch_optional(self.executor())
            .await?
            .ok_or(ApiError::NotFound)?;
        self.post_responses(vec![post], viewer)
            .await?
            .pop()
            .ok_or(ApiError::Internal)
    }

    pub async fn posts(
        &mut self,
        page: Page,
        viewer: i64,
        author: Option<i64>,
        feed: Feed,
    ) -> Result<Value> {
        if author.is_none() && feed == Feed::Write {
            return self.delivered_posts(page, viewer).await;
        }

        let mut query =
            QueryBuilder::new("SELECT id, author_id, body, created_at FROM posts WHERE ");
        if let Some(id) = author {
            self.user(id).await?;
            query.push("author_id = ").push_bind(id);
        } else {
            query
                .push("author_id IN (SELECT id FROM users WHERE id = ")
                .push_bind(viewer)
                .push(" UNION ALL SELECT followee_id FROM follows WHERE follower_id = ")
                .push_bind(viewer)
                .push(")");
        }
        paginate(&mut query, &page, "id");
        let mut rows: Vec<Post> = query.build_query_as().fetch_all(self.executor()).await?;
        let cursor = page.trim(&mut rows, |post| (post.created_at, post.id));
        Ok(json!({"items": self.post_responses(rows, viewer).await?, "next_cursor": cursor}))
    }

    async fn delivered_posts(&mut self, page: Page, viewer: i64) -> Result<Value> {
        let mut query = QueryBuilder::new(
            "SELECT post_id, created_at FROM feed_deliveries WHERE recipient_id = ",
        );
        query.push_bind(viewer);
        paginate(&mut query, &page, "post_id");
        let mut deliveries: Vec<DeliveryRow> =
            query.build_query_as().fetch_all(self.executor()).await?;
        let cursor = page.trim(&mut deliveries, |row| (row.created_at, row.post_id));
        if deliveries.is_empty() {
            return Ok(json!({"items": [], "next_cursor": cursor}));
        }
        let ids: Vec<_> = deliveries.iter().map(|row| row.post_id).collect();
        let mut posts: HashMap<_, _> = query_as::<_, Post>(
            "SELECT id, author_id, body, created_at FROM posts WHERE id = ANY($1)",
        )
        .bind(ids)
        .fetch_all(self.executor())
        .await?
        .into_iter()
        .map(|post| (post.id, post))
        .collect();
        let posts = deliveries
            .into_iter()
            .map(|row| posts.remove(&row.post_id).ok_or(ApiError::Internal))
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"items": self.post_responses(posts, viewer).await?, "next_cursor": cursor}))
    }

    pub async fn follows(&mut self, page: Page, user_id: i64, followers: bool) -> Result<Value> {
        self.user(user_id).await?;
        let (sql, peer) = if followers {
            (
                "SELECT created_at, follower_id AS peer_id FROM follows WHERE followee_id = ",
                "follower_id",
            )
        } else {
            (
                "SELECT created_at, followee_id AS peer_id FROM follows WHERE follower_id = ",
                "followee_id",
            )
        };
        let mut query = QueryBuilder::new(sql);
        query.push_bind(user_id);
        paginate(&mut query, &page, peer);
        let mut rows: Vec<FollowRow> = query.build_query_as().fetch_all(self.executor()).await?;
        let cursor = page.trim(&mut rows, |row| (row.created_at, row.peer_id));
        let people = self.authors(rows.iter().map(|row| row.peer_id)).await?;
        let items = rows
            .into_iter()
            .map(|row| {
                let user = people.get(&row.peer_id).ok_or(ApiError::Internal)?;
                Ok(json!({"user": user.summary(), "followed_at": timestamp(row.created_at)}))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"items": items, "next_cursor": cursor}))
    }

    pub async fn comments(&mut self, page: Page, post_id: i64) -> Result<Value> {
        let exists: bool = query_scalar("SELECT EXISTS (SELECT 1 FROM posts WHERE id = $1)")
            .bind(post_id)
            .fetch_one(self.executor())
            .await?;
        if !exists {
            return Err(ApiError::NotFound);
        }

        let mut query = QueryBuilder::new(
            "SELECT id, post_id, author_id, body, created_at FROM comments WHERE post_id = ",
        );
        query.push_bind(post_id);
        paginate(&mut query, &page, "id");
        let mut rows: Vec<Comment> = query.build_query_as().fetch_all(self.executor()).await?;
        let cursor = page.trim(&mut rows, |row| (row.created_at, row.id));
        let people = self.authors(rows.iter().map(|row| row.author_id)).await?;
        let items = rows
            .into_iter()
            .map(|row| {
                let author = people.get(&row.author_id).ok_or(ApiError::Internal)?;
                Ok(row.response(author))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"items": items, "next_cursor": cursor}))
    }

    async fn lock_post(&mut self, id: i64) -> Result<()> {
        query_scalar::<_, i64>("SELECT id FROM posts WHERE id = $1 FOR SHARE")
            .bind(id)
            .fetch_optional(self.executor())
            .await?
            .ok_or(ApiError::NotFound)?;
        Ok(())
    }

    async fn lock_author(&mut self, feed: Feed, author: i64) -> Result<()> {
        if feed == Feed::Write {
            // Serialize publish, deletion, and edge changes before they read recipient state.
            query("SELECT pg_advisory_xact_lock($1)")
                .bind(-author)
                .execute(self.executor())
                .await?;
        }
        Ok(())
    }

    pub async fn change_follow(
        &mut self,
        feed: Feed,
        viewer: i64,
        target: i64,
        follow: bool,
    ) -> Result<()> {
        if follow && viewer == target {
            return Err(ApiError::SelfFollow);
        }
        self.lock_author(feed, target).await?;
        query_scalar::<_, i64>("SELECT id FROM users WHERE id = $1 FOR SHARE")
            .bind(target)
            .fetch_optional(self.executor())
            .await?
            .ok_or(ApiError::NotFound)?;

        if follow {
            let inserted = query(
                "INSERT INTO follows (follower_id, followee_id) VALUES ($1, $2)
                 ON CONFLICT (follower_id, followee_id) DO NOTHING",
            )
            .bind(viewer)
            .bind(target)
            .execute(self.executor())
            .await?
            .rows_affected();
            if feed == Feed::Write && inserted > 0 {
                query(
                    "INSERT INTO feed_deliveries (recipient_id, post_id, author_id, created_at)
                     SELECT $1, id, author_id, created_at FROM posts WHERE author_id = $2",
                )
                .bind(viewer)
                .bind(target)
                .execute(self.executor())
                .await?;
            }
        } else {
            let removed = query("DELETE FROM follows WHERE follower_id = $1 AND followee_id = $2")
                .bind(viewer)
                .bind(target)
                .execute(self.executor())
                .await?
                .rows_affected();
            if feed == Feed::Write && removed > 0 {
                query("DELETE FROM feed_deliveries WHERE recipient_id = $1 AND author_id = $2")
                    .bind(viewer)
                    .bind(target)
                    .execute(self.executor())
                    .await?;
            }
        }
        Ok(())
    }

    pub async fn create_post(
        &mut self,
        feed: Feed,
        author: User,
        body: String,
    ) -> Result<(i64, Value)> {
        self.lock_author(feed, author.id).await?;
        let post: Post = query_as(
            "INSERT INTO posts (author_id, body) VALUES ($1, $2)
             RETURNING id, author_id, body, created_at",
        )
        .bind(author.id)
        .bind(body)
        .fetch_one(self.executor())
        .await?;
        if feed == Feed::Write {
            let rows = query(
                "INSERT INTO feed_deliveries (recipient_id, post_id, author_id, created_at)
                 SELECT author_id, id, author_id, created_at FROM posts WHERE id = $1
                 UNION ALL
                 SELECT follower_id, $1, $2, $3 FROM follows WHERE followee_id = $2",
            )
            .bind(post.id)
            .bind(author.id)
            .bind(post.created_at)
            .execute(self.executor())
            .await?
            .rows_affected();
            record(|stats| stats.deliveries = rows);
        }
        Ok((post.id, post.response(&author, 0, 0, false)))
    }

    pub async fn delete_post(&mut self, feed: Feed, viewer: i64, id: i64) -> Result<()> {
        self.lock_author(feed, viewer).await?;
        let author: i64 = query_scalar("SELECT author_id FROM posts WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(self.executor())
            .await?
            .ok_or(ApiError::NotFound)?;
        if author != viewer {
            return Err(ApiError::Forbidden);
        }
        query("DELETE FROM posts WHERE id = $1")
            .bind(id)
            .execute(self.executor())
            .await?;
        Ok(())
    }

    pub async fn change_like(&mut self, viewer: i64, post_id: i64, like: bool) -> Result<()> {
        self.lock_post(post_id).await?;
        let sql = if like {
            "INSERT INTO likes (post_id, user_id) VALUES ($1, $2)
             ON CONFLICT (post_id, user_id) DO NOTHING"
        } else {
            "DELETE FROM likes WHERE post_id = $1 AND user_id = $2"
        };
        query(sql)
            .bind(post_id)
            .bind(viewer)
            .execute(self.executor())
            .await?;
        Ok(())
    }

    pub async fn create_comment(
        &mut self,
        author: User,
        post_id: i64,
        body: String,
    ) -> Result<Value> {
        self.lock_post(post_id).await?;
        let comment: Comment = query_as(
            "INSERT INTO comments (post_id, author_id, body) VALUES ($1, $2, $3)
             RETURNING id, post_id, author_id, body, created_at",
        )
        .bind(post_id)
        .bind(author.id)
        .bind(body)
        .fetch_one(self.executor())
        .await?;
        Ok(comment.response(&author))
    }

    pub async fn delete_comment(&mut self, viewer: i64, id: i64) -> Result<()> {
        let author: i64 = query_scalar("SELECT author_id FROM comments WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(self.executor())
            .await?
            .ok_or(ApiError::NotFound)?;
        if author != viewer {
            return Err(ApiError::Forbidden);
        }
        query("DELETE FROM comments WHERE id = $1")
            .bind(id)
            .execute(self.executor())
            .await?;
        Ok(())
    }
}
