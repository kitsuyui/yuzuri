use std::{env, net::SocketAddr, path::PathBuf};
use yuzuri::{Store, app};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address: SocketAddr = env::var("YUZURI_BIND")
        .unwrap_or_else(|_| "127.0.0.1:8080".to_owned())
        .parse()?;
    let database = PathBuf::from(env::var("YUZURI_DB").unwrap_or_else(|_| "yuzuri.db".to_owned()));
    let store = Store::open(database)?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    eprintln!("yuzuri listening on {}", listener.local_addr()?);
    axum::serve(listener, app(store))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
