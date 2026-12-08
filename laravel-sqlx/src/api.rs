use std::sync::{Arc, OnceLock};

use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use laravel::routing::Router;
use rust_social_api::routes::{self, Method};
use rust_social_api::{self as api, ApiError, Result};
use rust_social_core::{Operation, Store, parse_id};
use rust_social_sqlx as store;
use sqlx::PgPool;

pub struct Settings {
    pool: OnceLock<PgPool>,
    common: api::Settings,
}

impl Settings {
    pub fn from_env() -> Arc<Self> {
        Arc::new(Self {
            pool: OnceLock::new(),
            common: api::Settings::from_env(),
        })
    }

    pub fn boot(&self) -> laravel::Result<()> {
        let pool = store::pool_from_env().map_err(laravel::Error::msg)?;
        self.pool.set(pool).expect("database pool initialized once");
        Ok(())
    }

    fn pool(&self) -> &PgPool {
        self.pool.get().expect("database pool initialized at boot")
    }
}

pub fn routes(route: &mut Router, settings: Arc<Settings>) {
    for entry in routes::ROUTES {
        let settings = Arc::clone(&settings);
        let operation = entry.operation;
        let handler = move |request: Request| handle(request, Arc::clone(&settings), operation);
        match entry.method {
            Method::Get => route.get(entry.path, handler),
            Method::Post => route.post(entry.path, handler),
            Method::Delete => route.delete(entry.path, handler),
        };
    }
    route.fallback(async || ApiError::NotFound.into_response());
}

async fn handle(request: Request, settings: Arc<Settings>, operation: Operation) -> Response {
    let response = async {
        let result = if matches!(operation, Operation::Login) {
            login(request, &settings).await
        } else {
            protected(request, &settings, operation).await
        };
        api::respond(result, |error| {
            laravel::report(laravel::Error::new(500, anyhow::Error::from_boxed(error)))
        })
    };
    api::with_diagnostics(settings.common.diagnostics, response).await
}

async fn login(request: Request, settings: &Settings) -> Result<Response> {
    api::login(request, &settings.common, async |username| {
        store::transaction(
            settings.pool(),
            Operation::Login.transaction_mode(),
            async |db| db.login_user(username).await,
        )
        .await
    })
    .await
}

fn resource(request: &Request) -> Result<i64> {
    request
        .uri()
        .path()
        .split('/')
        .nth(3)
        .and_then(parse_id)
        .ok_or(ApiError::InvalidRequest)
}

async fn protected(
    request: Request,
    settings: &Settings,
    operation: Operation,
) -> Result<Response> {
    let viewer = api::subject(&request, &settings.common).ok_or(ApiError::Unauthorized)?;
    store::transaction(settings.pool(), operation.transaction_mode(), async |db| {
        api::protected(db, request, &settings.common, operation, viewer, resource).await
    })
    .await
}
