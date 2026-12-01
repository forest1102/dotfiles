use agentctl_types::Observation;

use crate::core::commands::Output;
use crate::core::error::{Error, Result};

/// 標準出力に出す文字列。JSON だけのものは、人が読む形では整形した JSON にする。
pub fn render(output: &Output, json: bool) -> Result<String> {
    Ok(match output {
        Output::Json(value) if json => format!("{value}\n"),
        Output::Json(value) => format!("{value:#}\n"),
        Output::Text(text) => text.clone(),
        Output::Observations(observations) if !json => table(observations),
        Output::Observations(observations) => {
            let value =
                serde_json::to_string(observations).map_err(|error| Error::invalid(format!("failed to serialize output: {error}")))?;
            format!("{value}\n")
        }
    })
}

fn table(observations: &[Observation]) -> String {
    let rows: Vec<[String; 6]> = observations
        .iter()
        .map(|o| {
            [
                o.zellij_session.clone(),
                o.tab_name.clone(),
                o.pane_id.to_string(),
                format!("{} {:?}", o.state.glyph(), o.state).to_lowercase(),
                o.branch.clone().unwrap_or_default(),
                o.cwd.display().to_string(),
            ]
        })
        .collect();
    let header = ["SESSION", "TAB", "PANE", "STATE", "BRANCH", "CWD"].map(String::from);
    let widths: Vec<usize> = (0..header.len())
        .map(|column| std::iter::once(&header).chain(&rows).map(|row| row[column].chars().count()).max().unwrap_or(0))
        .collect();
    std::iter::once(&header)
        .chain(&rows)
        .map(|row| {
            let cells: Vec<String> = row.iter().zip(&widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
            format!("{}\n", cells.join("  ").trim_end())
        })
        .collect()
}
