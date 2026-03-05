use std::{env, fs::File, io::BufReader, net::SocketAddr, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use axum::{routing::get, Router};
use bollard::Docker;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::RootCertStore;
use tracing::info;

use crate::routes::{get_health_live, get_health_ready, get_routes, AppState};

mod container;
mod routes;
mod search;

fn load_certs(path: &str) -> Result<Vec<CertificateDer<'static>>> {
    let mut reader =
        BufReader::new(File::open(path).with_context(|| format!("open cert file {path}"))?);
    let certs = rustls_pemfile::certs(&mut reader).collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(certs)
}

fn load_private_key(path: &str) -> Result<PrivateKeyDer<'static>> {
    let mut reader =
        BufReader::new(File::open(path).with_context(|| format!("open key file {path}"))?);
    let mut keys = rustls_pemfile::pkcs8_private_keys(&mut reader)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if let Some(k) = keys.pop() {
        return Ok(PrivateKeyDer::Pkcs8(k));
    }
    anyhow::bail!("no PKCS#8 private key found in {path}")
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
            let _ = signal.recv().await;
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

    info!("Scout shutdown signal received");
}

#[tokio::main]
async fn main() -> Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();

    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let listen_addr = env::var("SCOUT_LISTEN_ADDR").unwrap_or_else(|_| "0.0.0.0:8081".to_string());
    let network = env::var("SCOUT_NETWORK").unwrap_or_else(|_| "herald-net".to_string());

    let docker =
        Docker::connect_with_unix("/var/run/docker.sock", 120, bollard::API_DEFAULT_VERSION)
            .or_else(|_| Docker::connect_with_local_defaults())?;

    let state = AppState { docker, network };

    let app = Router::new()
        .route("/routes", get(get_routes))
        .route("/health/live", get(get_health_live))
        .route("/health/ready", get(get_health_ready))
        .with_state(state);

    let addr: SocketAddr = listen_addr.parse()?;

    let tls_enabled =
        env::var("SCOUT_TLS_ENABLE").unwrap_or_else(|_| "false".to_string()) == "true";
    if tls_enabled {
        let cert_path = env::var("SCOUT_TLS_CERT_PATH").context("SCOUT_TLS_CERT_PATH missing")?;
        let key_path = env::var("SCOUT_TLS_KEY_PATH").context("SCOUT_TLS_KEY_PATH missing")?;
        let ca_path =
            env::var("SCOUT_TLS_CLIENT_CA_PATH").context("SCOUT_TLS_CLIENT_CA_PATH missing")?;

        let certs = load_certs(&cert_path)?;
        let key = load_private_key(&key_path)?;
        let ca_certs = load_certs(&ca_path)?;

        let mut roots = RootCertStore::empty();
        for cert in ca_certs {
            roots.add(cert)?;
        }
        let verifier = WebPkiClientVerifier::builder(Arc::new(roots)).build()?;

        let config = rustls::ServerConfig::builder()
            .with_client_cert_verifier(verifier)
            .with_single_cert(certs, key)?;

        let rustls_config = axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(config));
        let handle = axum_server::Handle::new();
        let shutdown_handle = handle.clone();
        tokio::spawn(async move {
            shutdown_signal().await;
            shutdown_handle.graceful_shutdown(Some(Duration::from_secs(10)));
        });

        info!("Scout listening with mTLS on https://{}", addr);
        axum_server::bind_rustls(addr, rustls_config)
            .handle(handle)
            .serve(app.into_make_service())
            .await?;
    } else {
        info!("Scout listening on http://{}", addr);
        let listener = tokio::net::TcpListener::bind(addr).await?;
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests;
