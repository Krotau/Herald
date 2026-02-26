use std::collections::HashMap;

use crate::{
    container::DiscoveredContainer,
    search::{route_from_container, routes_from_summaries},
};

fn base_container() -> DiscoveredContainer {
    let mut labels = HashMap::new();
    labels.insert("scout.enable".to_string(), "true".to_string());
    labels.insert("scout.prefix".to_string(), "/app1".to_string());

    DiscoveredContainer {
        labels,
        names: vec!["/svc-app1".to_string()],
        id: Some("container-id-1".to_string()),
        attached_to_network: true,
    }
}

#[test]
fn route_from_container_requires_enable_label() {
    let mut c = base_container();
    c.labels.remove("scout.enable");
    assert!(route_from_container(c).is_none());
}

#[test]
fn route_from_container_requires_valid_prefix() {
    let mut c = base_container();
    c.labels
        .insert("scout.prefix".to_string(), "app1".to_string());
    assert!(route_from_container(c).is_none());
}

#[test]
fn route_from_container_requires_network_attachment() {
    let mut c = base_container();
    c.attached_to_network = false;
    assert!(route_from_container(c).is_none());
}

#[test]
fn route_from_container_uses_defaults() {
    let route = route_from_container(base_container()).expect("expected route");
    assert_eq!(route.prefix, "/app1");
    assert_eq!(route.subdomain.as_deref(), Some("app1"));
    assert_eq!(route.upstream_host, "svc-app1");
    assert_eq!(route.upstream_port, 8080);
    assert_eq!(route.strip_prefix, "/app1");
    assert_eq!(route.container_name, "svc-app1");
}

#[test]
fn route_from_container_honors_custom_strip_and_port() {
    let mut c = base_container();
    c.labels
        .insert("scout.strip".to_string(), "/custom".to_string());
    c.labels
        .insert("scout.port".to_string(), "9090".to_string());

    let route = route_from_container(c).expect("expected route");
    assert_eq!(route.strip_prefix, "/custom");
    assert_eq!(route.upstream_port, 9090);
}

#[test]
fn route_from_container_honors_custom_subdomain() {
    let mut c = base_container();
    c.labels
        .insert("scout.subdomain".to_string(), "flow".to_string());

    let route = route_from_container(c).expect("expected route");
    assert_eq!(route.subdomain.as_deref(), Some("flow"));
}

#[test]
fn route_from_container_rejects_invalid_custom_subdomain() {
    let mut c = base_container();
    c.labels
        .insert("scout.subdomain".to_string(), "flow_app".to_string());
    assert!(route_from_container(c).is_none());
}

#[test]
fn route_from_container_falls_back_to_id_or_unknown_name() {
    let mut with_id = base_container();
    with_id.names = vec![];
    with_id.id = Some("abc123".to_string());
    let with_id_route = route_from_container(with_id).expect("expected route");
    assert_eq!(with_id_route.container_name, "abc123");
    assert_eq!(with_id_route.upstream_host, "abc123");

    let mut unknown = base_container();
    unknown.names = vec![];
    unknown.id = None;
    let unknown_route = route_from_container(unknown).expect("expected route");
    assert_eq!(unknown_route.container_name, "unknown");
}

#[test]
fn routes_from_summaries_filters_and_sorts_by_prefix() {
    let mk_summary = |prefix: &str, name: &str| bollard::models::ContainerSummary {
        labels: Some(HashMap::from([
            ("scout.enable".to_string(), "true".to_string()),
            ("scout.prefix".to_string(), prefix.to_string()),
        ])),
        names: Some(vec![format!("/{name}")]),
        id: Some(format!("id-{name}")),
        network_settings: Some(bollard::models::ContainerSummaryNetworkSettings {
            networks: Some(HashMap::from([(
                "herald-net".to_string(),
                bollard::models::EndpointSettings::default(),
            )])),
        }),
        ..Default::default()
    };

    let mut excluded = mk_summary("/zeta", "zeta");
    excluded.labels = Some(HashMap::from([
        ("scout.enable".to_string(), "false".to_string()),
        ("scout.prefix".to_string(), "/zeta".to_string()),
    ]));

    let routes = routes_from_summaries(
        vec![
            mk_summary("/beta", "beta"),
            excluded,
            mk_summary("/alpha", "alpha"),
        ],
        "herald-net",
    );

    assert_eq!(routes.len(), 2);
    assert_eq!(routes[0].prefix, "/alpha");
    assert_eq!(routes[1].prefix, "/beta");
}
