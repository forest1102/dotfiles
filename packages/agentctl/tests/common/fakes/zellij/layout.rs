use kdl::{KdlDocument, KdlNode};

#[derive(Clone)]
pub struct Layout(KdlDocument);

fn strings(node: &KdlNode) -> Vec<String> {
    node.entries()
        .iter()
        .filter(|entry| entry.name().is_none())
        .map(|entry| entry.value().as_string().expect("a string argument").to_string())
        .collect()
}

fn walk<'a>(doc: &'a KdlDocument, name: &str, found: &mut Vec<&'a KdlNode>) {
    for node in doc.nodes() {
        if node.name().value() == name {
            found.push(node);
        }
        if let Some(children) = node.children() {
            walk(children, name, found);
        }
    }
}

impl Layout {
    pub fn parse(text: &str) -> Result<Self, String> {
        text.parse().map(Self).map_err(|error| format!("invalid KDL layout: {error}"))
    }

    fn find(&self, name: &str) -> Vec<&KdlNode> {
        let mut found = Vec::new();
        walk(&self.0, name, &mut found);
        found
    }

    pub fn commands(&self) -> Vec<Vec<String>> {
        self.find("pane")
            .into_iter()
            .filter_map(|pane| {
                let command = pane.get("command")?.value().as_string()?.to_string();
                let args = pane.children().and_then(|children| children.get("args")).map(strings).unwrap_or_default();
                Some(std::iter::once(command).chain(args).collect())
            })
            .collect()
    }

    /// コマンド `command` のペインの属性（文字列か真偽値）。
    pub fn pane_property(&self, command: &str, key: &str) -> Option<String> {
        let pane =
            self.find("pane").into_iter().find(|pane| pane.get("command").and_then(|entry| entry.value().as_string()) == Some(command))?;
        let value = pane.get(key)?.value();
        value.as_string().map(str::to_string).or_else(|| value.as_bool().map(|flag| flag.to_string()))
    }

    pub fn plugins(&self) -> Vec<(String, String)> {
        self.find("plugin")
            .into_iter()
            .map(|plugin| {
                let location = plugin.get("location").and_then(|entry| entry.value().as_string()).expect("a plugin location");
                let mode = plugin.children().and_then(|children| children.get("mode")).map(strings).and_then(|mode| mode.first().cloned());
                (location.strip_prefix("file:").unwrap_or(location).to_string(), mode.unwrap_or_default())
            })
            .collect()
    }

    pub fn section(&self, name: &str) -> Option<Self> {
        self.find(name).first().and_then(|node| node.children()).cloned().map(Self)
    }

    pub fn has(&self, name: &str) -> bool {
        !self.find(name).is_empty()
    }
}
