use zellij_plugin_kit::infrastructure::host::Host;
use zellij_tile::prelude::*;
use zellij_workspaces::infrastructure::Workspaces;

register_plugin!(Host<Workspaces>);
