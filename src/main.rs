use async_trait::async_trait;
use pingora::prelude::*;

pub struct Gateway;

#[async_trait]
impl ProxyHttp for Gateway {
    type CTX = ();

    fn new_ctx(&self) -> Self::CTX {
        ()
    }

    async fn upstream_peer(
        &self,
        session: &mut Session,
        _ctx: &mut Self::CTX,
    ) -> Result<Box<HttpPeer>> {
        let path = session.req_header().uri.path();

        // Docker DNS names on the same network
        let (host, port) = if path.starts_with("/app1") {
            ("app1", 8080)
        } else if path.starts_with("/app2") {
            ("app2", 8080)
        } else {
            // default / unknown route
            ("app1", 8080)
        };

        // HTTP to upstream => use_tls = false, no SNI needed
        Ok(Box::new(HttpPeer::new((host, port), false, "".to_string())))
    }
}

fn main() {
    let mut server = Server::new(None).unwrap();
    server.bootstrap();

    let mut svc = http_proxy_service(&server.configuration, Gateway);
    svc.add_tcp("0.0.0.0:8080"); // expose one port

    server.add_service(svc);
    server.run_forever();
}
