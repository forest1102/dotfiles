//! shep（`@shepai/cli`）が今動かしているもの。`shep ps --json` の答えを、サイドバーの行に要るだけ読む。
//! shep は npm で入る外のツールなので、知らないフィールドは無視し、無いフィールドは空として読む。

use anodized::spec;
use serde::Deserialize;

/// `shep ps --json` の 1 行。daemon、feature のエージェント、feature に付かないエージェントの実行がある。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShepProcess {
    pub kind: String,
    pub pid: u32,
    /// `running` / `crashed` / `exited`（知らない値もそのまま持つ）。
    pub state: String,
    #[serde(default)]
    pub uptime_ms: Option<u64>,
    #[serde(default)]
    pub run_short_id: Option<String>,
    #[serde(default)]
    pub agent_name: Option<String>,
    #[serde(default)]
    pub feature_short_id: Option<String>,
    #[serde(default)]
    pub feature_name: Option<String>,
}

#[derive(Deserialize)]
struct ShepProcessList {
    processes: Vec<ShepProcess>,
}

/// web の daemon は、いつも動いていて作業ではないので出さない。
const DAEMON: &str = "daemon";

impl ShepProcess {
    pub fn crashed(&self) -> bool {
        self.state == "crashed"
    }

    /// 行の名前。feature の名前、なければエージェントの名前、実行の短い id、pid の順。
    pub fn label(&self) -> String {
        [&self.feature_name, &self.agent_name, &self.run_short_id]
            .into_iter()
            .flatten()
            .find(|name| !name.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| format!("pid {}", self.pid))
    }
}

/// サイドバーに出す行。daemon と、終わった実行（`--all` を付けないので普通は来ない）を除く。
#[spec(
    ensures: |ref result| result.as_ref().is_ok_and(|rows| rows.iter().all(|row| row.kind != DAEMON && row.state != "exited")) || result.is_err(),
)]
pub fn parse(json: &str) -> Result<Vec<ShepProcess>, String> {
    let list: ShepProcessList = serde_json::from_str(json).map_err(|e| format!("shep ps: {e}"))?;
    Ok(list.processes.into_iter().filter(|row| row.kind != DAEMON && row.state != "exited").collect())
}

/// 動いている時間を 3 桁ほどで（`45s`、`12m`、`3h`、`2d`）。
pub fn uptime(ms: u64) -> String {
    let secs = ms / 1000;
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        3600..86400 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `shep ps --json`（@shepai/cli 1.253）の実際の出力から、名前と pid だけを変えたもの。
    const PS: &str = r#"{
      "generatedAt": "2026-12-04T08:06:15.453Z",
      "processes": [
        {"kind": "daemon", "pid": 40778, "startedAt": "2026-12-04T05:45:17.172Z", "url": "http://localhost:4050",
         "state": "running", "cpuPercent": 0, "rssBytes": 155156480, "uptimeMs": 8458281},
        {"kind": "feature-agent", "pid": 78314, "startedAt": "2026-12-04T08:05:00.062Z",
         "runId": "c7cdf7e9-33fd-4b00-9a9c-a6d9cad98040", "runShortId": "c7cdf7e9", "runStatus": "running",
         "agentType": "claude-code", "agentName": "feature-agent", "featureId": "c07c088e-2f09-4a3b-a718-8dd1174f377d",
         "featureShortId": "c07c088e", "logPath": "/x/worker.log", "featureName": "サイドバーの統合",
         "state": "running", "cpuPercent": 0, "rssBytes": 142360576, "uptimeMs": 75391},
        {"kind": "agent-run", "pid": 5, "state": "crashed", "runShortId": "aa11bb22"}
      ],
      "summary": {"running": 2, "crashed": 1, "exited": 0}
    }"#;

    #[test]
    fn the_daemon_is_left_out_and_the_feature_and_the_bare_run_are_read() {
        let rows = parse(PS).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label(), "サイドバーの統合");
        assert_eq!(rows[0].feature_short_id.as_deref(), Some("c07c088e"));
        assert_eq!(rows[0].uptime_ms, Some(75391));
        assert!(!rows[0].crashed());
        assert_eq!(rows[1].label(), "aa11bb22", "a run without a feature or an agent name is named by its short id");
        assert!(rows[1].crashed());
        assert_eq!(rows[1].uptime_ms, None, "a crashed process has no uptime");
    }

    #[test]
    fn an_exited_run_is_not_running_and_a_nameless_one_is_named_by_its_pid() {
        let json = r#"{"processes": [
            {"kind": "agent-run", "pid": 1, "state": "exited", "featureName": "done"},
            {"kind": "something-new", "pid": 2, "state": "running", "featureName": " "}
        ]}"#;
        let rows = parse(json).unwrap();
        assert_eq!(rows.len(), 1, "an exited run is not shown");
        assert_eq!(rows[0].label(), "pid 2", "a blank name falls through to the pid");
    }

    #[test]
    fn output_that_is_not_the_list_is_an_error() {
        for bad in ["", "not json", "[]", r#"{"processes": [{"kind": "daemon"}]}"#] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(parse(r#"{"processes": []}"#), Ok(Vec::new()));
    }

    #[test]
    fn the_uptime_is_short() {
        assert_eq!(uptime(999), "0s");
        assert_eq!(uptime(59_000), "59s");
        assert_eq!(uptime(75_391), "1m");
        assert_eq!(uptime(3_600_000), "1h");
        assert_eq!(uptime(8_458_281), "2h");
        assert_eq!(uptime(90_000_000), "1d");
    }
}
