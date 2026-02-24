use async_trait::async_trait;
use http::Uri;
use pingora::prelude::*;

pub struct Gateway;

#[derive(Default)]
pub struct Ctx {
    upstream: Option<(&'static str, u16)>,
}

fn strip_prefix(path: &str, prefix: &str) -> String {
    match path.strip_prefix(prefix) {
        Some("") | None => "/".to_string(),
        Some(stripped) => stripped.to_string(),
    }
}

#[async_trait]
impl ProxyHttp for Gateway {
    type CTX = Ctx;

    fn new_ctx(&self) -> Self::CTX {
        Ctx::default()
    }

    async fn request_filter(&self, session: &mut Session, ctx: &mut Self::CTX) -> Result<bool> {
        let original_uri = session.req_header().uri.clone();
        let path = original_uri.path();

        let (upstream, new_path) = if path == "/app1" || path.starts_with("/app1/") {
            (("app1", 8080), strip_prefix(path, "/app1"))
        } else if path == "/app2" || path.starts_with("/app2/") {
            (("app2", 8080), strip_prefix(path, "/app2"))
        } else {
            // default / unknown route
            (("app1", 8080), path.to_string())
        };

        ctx.upstream = Some(upstream);

        let rewritten = if let Some(q) = original_uri.query() {
            format!("{new_path}?{q}")
        } else {
            new_path
        };

        let mut parts = original_uri.into_parts();
        parts.path_and_query = Some(rewritten.parse()?);
        session.req_header_mut().set_uri(Uri::from_parts(parts)?);

        Ok(false)
    }

    async fn upstream_peer(
        &self,
        _session: &mut Session,
        ctx: &mut Self::CTX,
    ) -> Result<Box<HttpPeer>> {
        let (host, port) = ctx.upstream.unwrap_or(("app1", 8080));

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
