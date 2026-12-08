mod api;

use std::net::SocketAddr;
use std::process::ExitCode;

use rust_social_api::fixture;

use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    if let Some(status) = fixture::run(std::env::args().skip(1)) {
        return status;
    }

    let pool = rust_social_sqlx::pool_from_env().expect("valid database configuration");
    let settings = api::Settings::from_env(pool);
    let app = api::router(settings);

    let host = std::env::var("SERVER_HOST").unwrap_or_else(|_| "127.0.0.1".to_owned());
    let port: u16 = std::env::var("SERVER_PORT")
        .unwrap_or_else(|_| "8000".to_owned())
        .parse()
        .expect("SERVER_PORT must be a valid port");
    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .expect("SERVER_HOST and SERVER_PORT must form a valid socket address");

    let listener = TcpListener::bind(addr)
        .await
        .expect("failed to bind TCP listener");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server error");

    ExitCode::SUCCESS
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
