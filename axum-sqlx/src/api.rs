use std::cell::Cell;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64;
use jiff::Timestamp;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::sync::Semaphore;

use crate::auth;
use crate::models;
use crate::store::{
    self, DIAGNOSTICS, Diagnostics, Feed, FollowList, RelationshipChange, TransactionMode,
};

pub type Result<T> = std::result::Result<T, ApiError>;

pub enum ApiError {
    InvalidRequest,
    InvalidCursor,
    Unauthorized,
    Forbidden,
    NotFound,
    SelfFollow,
    UnsupportedMediaType,
    Internal,
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        eprintln!("database error: {error}");
        Self::Internal
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "The request is invalid.",
            ),
            Self::InvalidCursor => (
                StatusCode::BAD_REQUEST,
                "invalid_cursor",
                "The cursor does not match this list.",
            ),
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Authentication failed.",
            ),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden",
                "You do not own this resource.",
            ),
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                "not_found",
                "The resource does not exist.",
            ),
            Self::SelfFollow => (
                StatusCode::CONFLICT,
                "self_follow",
                "You cannot follow yourself.",
            ),
            Self::UnsupportedMediaType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                "Expected application/json.",
            ),
            Self::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "An internal error occurred.",
            ),
        };
        let mut response = (
            status,
            Json(json!({"error": {"code": code, "message": message}})),
        )
            .into_response();
        if status == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static("Bearer realm=\"ngecap\""),
            );
        }
        response
    }
}

#[derive(Clone, Copy)]
enum Operation {
    Login,
    GetUser,
    ListUserPosts,
    ListFollowers,
    ListFollowing,
    FollowUser,
    UnfollowUser,
    GetTimeline,
    CreatePost,
    GetPost,
    DeletePost,
    LikePost,
    UnlikePost,
    ListComments,
    CreateComment,
    DeleteComment,
}

impl Operation {
    fn list_id(self) -> &'static str {
        match self {
            Self::ListUserPosts => "listUserPosts",
            Self::ListFollowers => "listFollowers",
            Self::ListFollowing => "listFollowing",
            Self::GetTimeline => "getTimeline",
            Self::ListComments => "listComments",
            _ => unreachable!("only list operations have cursors"),
        }
    }

    fn transaction_mode(self) -> TransactionMode {
        match self {
            Self::Login
            | Self::GetUser
            | Self::ListUserPosts
            | Self::ListFollowers
            | Self::ListFollowing
            | Self::GetTimeline
            | Self::GetPost
            | Self::ListComments => TransactionMode::ReadOnlySnapshot,
            Self::FollowUser
            | Self::UnfollowUser
            | Self::CreatePost
            | Self::DeletePost
            | Self::LikePost
            | Self::UnlikePost
            | Self::CreateComment
            | Self::DeleteComment => TransactionMode::ReadWrite,
        }
    }
}

pub struct Settings {
    pool: PgPool,
    key: Vec<u8>,
    dummy_hash: String,
    login_slots: Arc<Semaphore>,
    feed: Feed,
    diagnostics: bool,
}

impl Settings {
    pub fn from_env(pool: PgPool) -> Arc<Self> {
        let feed = match std::env::var("FEED_MODE").as_deref().unwrap_or("read") {
            "read" => Feed::Read,
            "write" => Feed::Write,
            _ => panic!("FEED_MODE must be read or write"),
        };
        Arc::new(Self {
            pool,
            key: auth::key_from_env(),
            dummy_hash: auth::dummy_hash(),
            login_slots: Arc::new(Semaphore::new(8)),
            feed,
            diagnostics: std::env::var("BENCH_DIAGNOSTICS").as_deref() == Ok("1"),
        })
    }
}

pub fn router(settings: Arc<Settings>) -> Router {
    macro_rules! without_id {
        ($operation:ident) => {
            |State(settings): State<Arc<Settings>>, request: Request| async move {
                handle(request, settings, Operation::$operation, None).await
            }
        };
    }
    macro_rules! with_id {
        ($operation:ident) => {
            |State(settings): State<Arc<Settings>>,
             Path(raw_id): Path<String>,
             request: Request| async move {
                handle(request, settings, Operation::$operation, Some(raw_id)).await
            }
        };
    }

    let api = Router::new()
        .route("/auth/login", routing::post(without_id!(Login)))
        .route("/users/{userId}", routing::get(with_id!(GetUser)))
        .route(
            "/users/{userId}/posts",
            routing::get(with_id!(ListUserPosts)),
        )
        .route(
            "/users/{userId}/followers",
            routing::get(with_id!(ListFollowers)),
        )
        .route(
            "/users/{userId}/following",
            routing::get(with_id!(ListFollowing)),
        )
        .route(
            "/users/{userId}/follow",
            routing::post(with_id!(FollowUser)).delete(with_id!(UnfollowUser)),
        )
        .route("/timeline", routing::get(without_id!(GetTimeline)))
        .route("/posts", routing::post(without_id!(CreatePost)))
        .route(
            "/posts/{postId}",
            routing::get(with_id!(GetPost)).delete(with_id!(DeletePost)),
        )
        .route(
            "/posts/{postId}/like",
            routing::post(with_id!(LikePost)).delete(with_id!(UnlikePost)),
        )
        .route(
            "/posts/{postId}/comments",
            routing::get(with_id!(ListComments)).post(with_id!(CreateComment)),
        )
        .route(
            "/comments/{commentId}",
            routing::delete(with_id!(DeleteComment)),
        )
        .fallback(async || ApiError::NotFound.into_response())
        .with_state(settings);

    Router::new()
        .nest("/v1", api)
        .fallback(async || ApiError::NotFound.into_response())
}

async fn handle(
    request: Request,
    settings: Arc<Settings>,
    operation: Operation,
    raw_id: Option<String>,
) -> Response {
    let response = async {
        let result = if matches!(operation, Operation::Login) {
            login(request, &settings).await
        } else {
            protected(request, &settings, operation, raw_id.as_deref()).await
        };
        result.unwrap_or_else(IntoResponse::into_response)
    };
    if !settings.diagnostics {
        return response.await;
    }
    DIAGNOSTICS
        .scope(Cell::new(Diagnostics::default()), async {
            let mut response = response.await;
            let stats = DIAGNOSTICS.with(Cell::get);
            for (header, value) in [
                ("x-bench-queries", u128::from(stats.queries)),
                ("x-bench-pool-wait-us", stats.pool_wait.as_micros()),
                ("x-bench-deliveries", u128::from(stats.deliveries)),
            ] {
                response.headers_mut().insert(
                    header,
                    HeaderValue::from_str(&value.to_string())
                        .expect("decimal count is a valid header value"),
                );
            }
            response
        })
        .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    username: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    body: String,
}

async fn read_json<T: DeserializeOwned>(request: Request) -> Result<T> {
    let mut content_types = request.headers().get_all(header::CONTENT_TYPE).iter();
    let media_type = content_types
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<mime::Mime>().ok());
    if content_types.next().is_some()
        || !media_type.is_some_and(|media_type| {
            media_type.essence_str() == "application/json"
                && media_type.params().count() <= 1
                && media_type
                    .params()
                    .all(|(key, value)| key == mime::CHARSET && value == mime::UTF_8)
        })
    {
        return Err(ApiError::UnsupportedMediaType);
    }
    let bytes = body::to_bytes(request.into_body(), 64 * 1024)
        .await
        .map_err(|_| ApiError::InvalidRequest)?;
    serde_json::from_slice(&bytes).map_err(|_| ApiError::InvalidRequest)
}

async fn read_body(request: Request, maximum: usize) -> Result<String> {
    let Body { body } = read_json(request).await?;
    if body.chars().count() > maximum
        || body.contains('\0')
        || body
            .trim_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c'])
            .is_empty()
    {
        return Err(ApiError::InvalidRequest);
    }
    Ok(body)
}

async fn login(request: Request, settings: &Settings) -> Result<Response> {
    let Credentials { username, password } = read_json(request).await?;
    if !(3..=30).contains(&username.len())
        || !username
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        || !(1..=256).contains(&password.chars().count())
    {
        return Err(ApiError::InvalidRequest);
    }
    let user = store::transaction(
        &settings.pool,
        Operation::Login.transaction_mode(),
        async |db| db.login_user(&username).await,
    )
    .await?;
    let hash = user
        .as_ref()
        .map_or(&settings.dummy_hash, |user| &user.password_hash)
        .clone();
    let permit = Arc::clone(&settings.login_slots)
        .acquire_owned()
        .await
        .map_err(|_| ApiError::Internal)?;
    let valid = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        auth::verify_password(&password, &hash)
    })
    .await
    .map_err(|_| ApiError::Internal)?;
    let user = user.filter(|_| valid).ok_or(ApiError::Unauthorized)?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "access_token": auth::sign(user.id, &settings.key),
            "token_type": "Bearer",
            "expires_in": auth::TOKEN_LIFETIME,
            "user": user.summary(),
        })),
    )
        .into_response())
}

fn subject(request: &Request, settings: &Settings) -> Option<i64> {
    let mut headers = request.headers().get_all(header::AUTHORIZATION).iter();
    let mut parts = headers.next()?.to_str().ok()?.split_ascii_whitespace();
    let scheme = parts.next()?;
    let token = parts.next()?;
    if !scheme.eq_ignore_ascii_case("Bearer") || parts.next().is_some() || headers.next().is_some()
    {
        return None;
    }
    auth::verify(token, &settings.key)
}

fn resource_id(raw_id: Option<&str>) -> Result<i64> {
    raw_id
        .and_then(models::parse_id)
        .ok_or(ApiError::InvalidRequest)
}

async fn protected(
    request: Request,
    settings: &Settings,
    operation: Operation,
    raw_id: Option<&str>,
) -> Result<Response> {
    let viewer = subject(&request, settings).ok_or(ApiError::Unauthorized)?;
    store::transaction(&settings.pool, operation.transaction_mode(), async |db| {
        let user = db.user(viewer).await.map_err(|error| match error {
            ApiError::NotFound => ApiError::Unauthorized,
            other => other,
        })?;
        let feed = settings.feed;
        use Operation::*;
        let value = match operation {
            GetUser => db.user(resource_id(raw_id)?).await?.profile(),
            GetPost => db.get_post(resource_id(raw_id)?, viewer).await?,
            GetTimeline => {
                let page = Page::parse(request.uri().query(), operation, viewer, None)?;
                db.posts(page, viewer, None, feed).await?
            }
            ListUserPosts | ListFollowers | ListFollowing | ListComments => {
                let id = resource_id(raw_id)?;
                let page = Page::parse(request.uri().query(), operation, viewer, Some(id))?;
                match operation {
                    ListUserPosts => db.posts(page, viewer, Some(id), feed).await?,
                    ListFollowers => db.follows(page, id, FollowList::Followers).await?,
                    ListFollowing => db.follows(page, id, FollowList::Following).await?,
                    ListComments => db.comments(page, id).await?,
                    _ => unreachable!(),
                }
            }
            CreatePost => {
                let (id, value) = db
                    .create_post(feed, user, read_body(request, 280).await?)
                    .await?;
                return Ok((
                    StatusCode::CREATED,
                    [(header::LOCATION, format!("/v1/posts/{id}"))],
                    Json(value),
                )
                    .into_response());
            }
            CreateComment => {
                let id = resource_id(raw_id)?;
                let value = db
                    .create_comment(user, id, read_body(request, 500).await?)
                    .await?;
                return Ok((StatusCode::CREATED, Json(value)).into_response());
            }
            _ => {
                let id = resource_id(raw_id)?;
                match operation {
                    FollowUser => {
                        db.change_follow(feed, viewer, id, RelationshipChange::Add)
                            .await?
                    }
                    UnfollowUser => {
                        db.change_follow(feed, viewer, id, RelationshipChange::Remove)
                            .await?
                    }
                    LikePost => db.change_like(viewer, id, RelationshipChange::Add).await?,
                    UnlikePost => {
                        db.change_like(viewer, id, RelationshipChange::Remove)
                            .await?
                    }
                    DeletePost => db.delete_post(feed, viewer, id).await?,
                    DeleteComment => db.delete_comment(viewer, id).await?,
                    _ => unreachable!(),
                }
                return Ok(StatusCode::NO_CONTENT.into_response());
            }
        };
        Ok(Json(value).into_response())
    })
    .await
}

pub struct Page {
    operation: &'static str,
    viewer: i64,
    resource: Option<i64>,
    limit: usize,
    pub after: Option<(OffsetDateTime, i64)>,
}

impl Page {
    fn parse(
        query: Option<&str>,
        operation: Operation,
        viewer: i64,
        resource: Option<i64>,
    ) -> Result<Self> {
        let mut limit = None;
        let mut cursor = None;
        for (name, value) in
            serde_urlencoded::from_str::<Vec<(String, String)>>(query.unwrap_or_default())
                .map_err(|_| ApiError::InvalidRequest)?
        {
            match name.as_str() {
                "limit" if limit.is_none() => {
                    limit = Some(
                        value
                            .parse::<usize>()
                            .ok()
                            .filter(|value| (1..=100).contains(value))
                            .ok_or(ApiError::InvalidRequest)?,
                    );
                }
                "cursor" if cursor.is_none() => cursor = Some(value),
                "limit" | "cursor" => return Err(ApiError::InvalidRequest),
                _ => {}
            }
        }
        let mut page = Self {
            operation: operation.list_id(),
            viewer,
            resource,
            limit: limit.unwrap_or(20),
            after: None,
        };
        if let Some(cursor) = cursor {
            page.after = Some(page.decode(&cursor).ok_or(ApiError::InvalidCursor)?);
        }
        Ok(page)
    }

    fn decode(&self, cursor: &str) -> Option<(OffsetDateTime, i64)> {
        if cursor.len() > 256 {
            return None;
        }
        let bytes = BASE64.decode(cursor).ok()?;
        let (version, operation, viewer, resource, time, id): (
            u8,
            &str,
            &str,
            Option<&str>,
            &str,
            &str,
        ) = serde_json::from_slice(&bytes).ok()?;
        let parsed_time: Timestamp = time.parse().ok()?;
        let parsed_time =
            OffsetDateTime::from_unix_timestamp_nanos(parsed_time.as_nanosecond()).ok()?;
        let parsed_resource = match resource {
            Some(id) => Some(models::parse_id(id)?),
            None => None,
        };
        if version != 1
            || operation != self.operation
            || models::parse_id(viewer)? != self.viewer
            || parsed_resource != self.resource
            || time.len() != 27
            || time.starts_with("0000")
            || models::timestamp(parsed_time) != time
        {
            return None;
        }
        Some((parsed_time, models::parse_id(id)?))
    }

    pub fn fetch(&self) -> i64 {
        self.limit as i64 + 1
    }

    pub fn trim<T>(
        &self,
        rows: &mut Vec<T>,
        key: impl FnOnce(&T) -> (OffsetDateTime, i64),
    ) -> Option<String> {
        if rows.len() <= self.limit {
            return None;
        }
        rows.truncate(self.limit);
        let (time, id) = key(rows.last()?);
        let bytes = serde_json::to_vec(&(
            1,
            self.operation,
            self.viewer.to_string(),
            self.resource.map(|id| id.to_string()),
            models::timestamp(time),
            id.to_string(),
        ))
        .expect("cursor is serializable");
        Some(BASE64.encode(bytes))
    }
}
