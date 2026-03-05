use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use pingora::prelude::*;
use pingora::server::ShutdownWatch;
use pingora::services::background::{background_service, BackgroundService};
use tokio::runtime::Runtime;
use tokio::sync::broadcast;

mod config;
mod cqrs;
mod dashboard;
mod db;
mod gateway;
mod routing;
mod secrets;

use config::load_config;
use db::Database;

use gateway::{Gateway, UpstreamActivityEvent};

struct GatewayShutdownTracker {
    flag: Arc<AtomicBool>,
}

#[async_trait]
impl BackgroundService for GatewayShutdownTracker {
    async fn start(&self, mut shutdown: ShutdownWatch) {
        let _ = shutdown.changed().await;
        self.flag.store(true, Ordering::Relaxed);
    }
}

fn main() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = Arc::new(load_config("config.yml"));
    // Keep the startup runtime alive for the process lifetime so SQLx/SeaORM
    // background tasks are not tied to a dropped executor.
    let db_runtime = Box::leak(Box::new(
        Runtime::new().expect("failed to create startup runtime"),
    ));
    let db = Arc::new(
        db_runtime
            .block_on(Database::from_env())
            .expect("failed to initialize database"),
    );
    let (events_tx, _) = broadcast::channel::<UpstreamActivityEvent>(1024);
    let shutdown_flag = Arc::new(AtomicBool::new(false));

    let mut server = Server::new(None).unwrap();
    server.bootstrap();

    let gateway = Gateway::from_config(config.clone(), events_tx, db, shutdown_flag.clone());

    let mut svc = http_proxy_service(&server.configuration, gateway);

    if let (Ok(cert), Ok(key), Ok(tls_addr)) = (
        std::env::var("HERALD_TLS_CERT_PATH"),
        std::env::var("HERALD_TLS_KEY_PATH"),
        std::env::var("HERALD_TLS_LISTEN_ADDR"),
    ) {
        let _ = svc.add_tls(&tls_addr, &cert, &key);
    } else {
        svc.add_tcp(&config.listen_addr);
    }

    server.add_service(svc);
    server.add_service(background_service(
        "gateway-shutdown-tracker",
        GatewayShutdownTracker {
            flag: shutdown_flag,
        },
    ));
    server.run_forever();
}
