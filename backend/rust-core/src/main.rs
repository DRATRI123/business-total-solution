use anyhow::bail;
use businessos_server::{AppState, app, config::Config, db, openapi};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let command = std::env::args().nth(1).unwrap_or_else(|| "serve".into());
    if command == "openapi" {
        println!("{}", openapi().to_pretty_json()?);
        return Ok(());
    }
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    if std::env::var("LOG_FORMAT").as_deref() == Ok("json") {
        tracing_subscriber::fmt().json().with_env_filter(filter).init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
    let config = Config::from_env()?;
    let database = db::Db::connect(&config.database_url, config.db_max_connections).await?;
    match command.as_str() {
        "migrate" => {
            db::MIGRATOR.run(database.pool()).await?;
            tracing::info!("migrations applied");
        }
        "serve" => {
            database.ensure_rls_applies().await?;
            let listener = tokio::net::TcpListener::bind(&config.bind).await?;
            tracing::info!(addr = %listener.local_addr()?, "listening");
            let app = app(AppState::new(database, config));
            axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .with_graceful_shutdown(shutdown())
                .await?;
        }
        other => bail!("unknown command {other:?}; use serve, migrate or openapi"),
    }
    Ok(())
}

#[cfg(unix)]
async fn shutdown() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate()).expect("install SIGTERM handler");
    tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
}

#[cfg(not(unix))]
async fn shutdown() {
    let _ = tokio::signal::ctrl_c().await;
}
