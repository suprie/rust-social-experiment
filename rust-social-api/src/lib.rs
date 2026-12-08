pub mod auth;
pub mod fixture;
pub mod routes;

use std::future::Future;
use std::sync::Arc;

use axum::Json;
use axum::body;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rust_social_core::diagnostics;
use rust_social_core::{
    DatabaseError, Feed, FollowList, Operation, Page, PageError, RelationshipChange, Store,
    StoreError, User,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use tokio::sync::Semaphore;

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
    Database(DatabaseError),
}

impl From<PageError> for ApiError {
    fn from(error: PageError) -> Self {
        match error {
            PageError::InvalidRequest => Self::InvalidRequest,
            PageError::InvalidCursor => Self::InvalidCursor,
        }
    }
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Forbidden => Self::Forbidden,
            StoreError::NotFound => Self::NotFound,
            StoreError::SelfFollow => Self::SelfFollow,
            StoreError::Internal => Self::Internal,
            StoreError::Database(error) => Self::Database(error),
        }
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
            Self::Internal | Self::Database(_) => (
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
                HeaderValue::from_static("Bearer realm=\"rust-social\""),
            );
        }
        response
    }
}

pub struct Settings {
    key: Vec<u8>,
    dummy_hash: String,
    login_slots: Arc<Semaphore>,
    feed: Feed,
    pub diagnostics: bool,
}

impl Settings {
    pub fn from_env() -> Self {
        let feed = match std::env::var("FEED_MODE").as_deref().unwrap_or("read") {
            "read" => Feed::Read,
            "write" => Feed::Write,
            _ => panic!("FEED_MODE must be read or write"),
        };
        Self {
            key: auth::key_from_env(),
            dummy_hash: auth::dummy_hash(),
            login_slots: Arc::new(Semaphore::new(8)),
            feed,
            diagnostics: std::env::var("BENCH_DIAGNOSTICS").as_deref() == Ok("1"),
        }
    }
}

pub async fn with_diagnostics(enabled: bool, response: impl Future<Output = Response>) -> Response {
    if !enabled {
        return response.await;
    }

    let (mut response, stats) = diagnostics::measure(response).await;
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
}

pub fn respond(result: Result<Response>, report: impl FnOnce(DatabaseError)) -> Response {
    match result {
        Ok(response) => response,
        Err(ApiError::Database(error)) => {
            report(error);
            ApiError::Internal.into_response()
        }
        Err(error) => error.into_response(),
    }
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

pub async fn login(
    request: Request,
    settings: &Settings,
    find_user: impl AsyncFnOnce(&str) -> rust_social_core::Result<Option<User>>,
) -> Result<Response> {
    let Credentials { username, password } = read_json(request).await?;
    if !(3..=30).contains(&username.len())
        || !username
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        || !(1..=256).contains(&password.chars().count())
    {
        return Err(ApiError::InvalidRequest);
    }
    let user = find_user(&username).await?;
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

pub fn subject(request: &Request, settings: &Settings) -> Option<i64> {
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

pub async fn protected(
    db: &mut impl Store,
    request: Request,
    settings: &Settings,
    operation: Operation,
    viewer: i64,
    resource: impl Fn(&Request) -> Result<i64>,
) -> Result<Response> {
    let user = db.user(viewer).await.map_err(|error| match error {
        StoreError::NotFound => ApiError::Unauthorized,
        other => ApiError::from(other),
    })?;
    let feed = settings.feed;
    use Operation::*;
    let value = match operation {
        GetUser => db.user(resource(&request)?).await?.profile(),
        GetPost => db.get_post(resource(&request)?, viewer).await?,
        GetTimeline => {
            let page = Page::parse(request.uri().query(), operation, viewer, None)?;
            db.posts(page, viewer, None, feed).await?
        }
        ListUserPosts | ListFollowers | ListFollowing | ListComments => {
            let id = resource(&request)?;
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
            let id = resource(&request)?;
            let value = db
                .create_comment(user, id, read_body(request, 500).await?)
                .await?;
            return Ok((StatusCode::CREATED, Json(value)).into_response());
        }
        _ => {
            let id = resource(&request)?;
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
}
