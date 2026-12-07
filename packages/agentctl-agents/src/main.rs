use agentctl_agents::infrastructure::Agents;
use zellij_plugin_kit::infrastructure::host::Host;
use zellij_tile::prelude::*;

register_plugin!(Host<Agents>);
