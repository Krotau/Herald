use std::collections::HashMap;

use anyhow::Result;
use bollard::{container::ListContainersOptions, Docker};

#[derive(Debug, Clone)]
pub(crate) struct DiscoveredContainer {
    pub(crate) labels: HashMap<String, String>,
    pub(crate) names: Vec<String>,
    pub(crate) id: Option<String>,
    pub(crate) attached_to_network: bool,
}

pub(crate) async fn list_running_containers(
    docker: &Docker,
) -> Result<Vec<bollard::models::ContainerSummary>> {
    let opts = Some(ListContainersOptions::<String> {
        all: false,
        filters: HashMap::new(),
        ..Default::default()
    });

    let containers = docker.list_containers(opts).await?;
    Ok(containers)
}

impl DiscoveredContainer {
    pub(crate) fn from_summary(summary: &bollard::models::ContainerSummary, network: &str) -> Self {
        let attached_to_network = summary
            .network_settings
            .as_ref()
            .and_then(|ns| ns.networks.as_ref())
            .map(|nets| nets.contains_key(network))
            .unwrap_or(false);

        Self {
            labels: summary.labels.clone().unwrap_or_default(),
            names: summary.names.clone().unwrap_or_default(),
            id: summary.id.clone(),
            attached_to_network,
        }
    }
}
