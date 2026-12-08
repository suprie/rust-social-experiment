use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing;
use rust_social_api::routes::{self, Method};
use rust_social_api::{self as api, ApiError, Result};
use rust_social_core::{Operation, Store, parse_id};
use rust_social_sqlx as store;
use sqlx::PgPool;

pub struct Settings {
    pool: PgPool,
    common: api::Settings,
}

impl Settings {
    pub fn from_env(pool: PgPool) -> Arc<Self> {
        Arc::new(Self {
            pool,
            common: api::Settings::from_env(),
        })
    }
}

pub fn router(settings: Arc<Settings>) -> Router {
    let mut router = Router::new();
    for route in routes::ROUTES {
        let method = match route.method {
            Method::Get => routing::MethodFilter::GET,
            Method::Post => routing::MethodFilter::POST,
            Method::Delete => routing::MethodFilter::DELETE,
        };
        let operation = route.operation;
        let handler = if route.path.contains('{') {
            routing::on(
                method,
                move |State(settings): State<Arc<Settings>>,
                      Path(raw_id): Path<String>,
                      request: Request| async move {
                    handle(request, settings, operation, Some(raw_id)).await
                },
            )
        } else {
            routing::on(
                method,
                move |State(settings): State<Arc<Settings>>, request: Request| async move {
                    handle(request, settings, operation, None).await
                },
            )
        };
        router = router.route(route.path, handler);
    }
    let router = router
        .fallback(async || ApiError::NotFound.into_response())
        .with_state(settings);
    Router::new()
        .nest(routes::PREFIX, router)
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
        api::respond(result, |error| eprintln!("database error: {error}"))
    };
    api::with_diagnostics(settings.common.diagnostics, response).await
}

async fn login(request: Request, settings: &Settings) -> Result<Response> {
    api::login(request, &settings.common, async |username| {
        store::transaction(
            &settings.pool,
            Operation::Login.transaction_mode(),
            async |db| db.login_user(username).await,
        )
        .await
    })
    .await
}

fn resource_id(raw_id: Option<&str>) -> Result<i64> {
    raw_id.and_then(parse_id).ok_or(ApiError::InvalidRequest)
}

async fn protected(
    request: Request,
    settings: &Settings,
    operation: Operation,
    raw_id: Option<&str>,
) -> Result<Response> {
    let viewer = api::subject(&request, &settings.common).ok_or(ApiError::Unauthorized)?;
    store::transaction(&settings.pool, operation.transaction_mode(), async |db| {
        api::protected(db, request, &settings.common, operation, viewer, |_| {
            resource_id(raw_id)
        })
        .await
    })
    .await
}
