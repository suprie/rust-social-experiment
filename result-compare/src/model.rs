use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
pub struct PercentileStats {
    #[serde(default)]
    pub avg: f64,
    #[serde(rename = "p(50)", default)]
    pub p50: f64,
    #[serde(rename = "p(95)", default)]
    pub p95: f64,
    #[serde(rename = "p(99)", default)]
    pub p99: f64,
    #[serde(default)]
    pub max: f64,
}

impl PercentileStats {
    pub fn get(&self, metric: StatMetric) -> f64 {
        match metric {
            StatMetric::P50 => self.p50,
            StatMetric::P95 => self.p95,
            StatMetric::P99 => self.p99,
            StatMetric::Avg => self.avg,
            StatMetric::Max => self.max,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatMetric {
    P50,
    P95,
    P99,
    Avg,
    Max,
}

impl StatMetric {
    pub const ALL: [StatMetric; 5] = [
        StatMetric::P50,
        StatMetric::P95,
        StatMetric::P99,
        StatMetric::Avg,
        StatMetric::Max,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StatMetric::P50 => "P50",
            StatMetric::P95 => "P95",
            StatMetric::P99 => "P99",
            StatMetric::Avg => "Avg",
            StatMetric::Max => "Max",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricCategory {
    LatencyMs,
    Queries,
    PoolWaitUs,
}

impl MetricCategory {
    pub const ALL: [MetricCategory; 3] = [
        MetricCategory::LatencyMs,
        MetricCategory::Queries,
        MetricCategory::PoolWaitUs,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MetricCategory::LatencyMs => "Latency (ms)",
            MetricCategory::Queries => "SQL Queries",
            MetricCategory::PoolWaitUs => "Pool Wait (us)",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            MetricCategory::LatencyMs => "ms",
            MetricCategory::Queries => "q",
            MetricCategory::PoolWaitUs => "us",
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct OperationStats {
    #[serde(default)]
    pub samples: u64,
    #[serde(default)]
    pub target_ms: f64,
    #[serde(default)]
    pub latency_ms: PercentileStats,
    #[serde(default)]
    pub queries: Option<PercentileStats>,
    #[serde(default)]
    pub pool_wait_estimate_us: Option<PercentileStats>,
}

impl OperationStats {
    pub fn stats_for(&self, category: MetricCategory) -> Option<&PercentileStats> {
        match category {
            MetricCategory::LatencyMs => Some(&self.latency_ms),
            MetricCategory::Queries => self.queries.as_ref(),
            MetricCategory::PoolWaitUs => self.pool_wait_estimate_us.as_ref(),
        }
    }

    pub fn p99_passes_target(&self) -> Option<bool> {
        if self.samples == 0 || self.target_ms <= 0.0 {
            None
        } else {
            Some(self.latency_ms.p99 < self.target_ms)
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct K6Summary {
    #[serde(default)]
    pub workload: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub seconds: u64,
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub offered_rps: f64,
    #[serde(default)]
    pub completed: u64,
    #[serde(default)]
    pub achieved_rps: f64,
    #[serde(default)]
    pub unexpected_failure_rate: Option<f64>,
    #[serde(default)]
    pub dropped_iterations: u64,
    #[serde(default)]
    pub deliveries_per_post: Option<PercentileStats>,
    #[serde(default)]
    pub diagnostics: bool,
    #[serde(default)]
    pub operations: BTreeMap<String, OperationStats>,
}

impl K6Summary {
    pub fn failure_rate_ok(&self) -> bool {
        self.unexpected_failure_rate
            .map(|r| r < 0.001)
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone)]
pub struct LoadedResult {
    pub id: usize,
    pub label: String,
    pub color_index: usize,
    pub visible: bool,
    pub summary: K6Summary,
}

impl LoadedResult {
    pub fn short_meta(&self) -> String {
        let workload = if self.summary.workload.is_empty() {
            "unknown"
        } else {
            &self.summary.workload
        };
        let phase = if self.summary.phase.is_empty() {
            "?"
        } else {
            &self.summary.phase
        };
        format!(
            "{} · {} · {:.0} RPS · {}s",
            workload, phase, self.summary.offered_rps, self.summary.seconds
        )
    }
}

/// Derive a clean display label from a file path.
/// For generic names like `k6.json`, include the parent directory name.
pub fn label_from_path(path: &Path) -> String {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("result.json");
    let stem = path
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or(file_name);

    if matches!(file_name, "k6.json" | "summary.json" | "warm.json") {
        if let Some(parent) = path.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()) {
            return format!("{}/{}", parent, stem);
        }
    }
    stem.to_string()
}

/// Parse a result JSON file into one or more `(sub_label, K6Summary)` entries.
/// Supports:
/// 1. Direct `K6Summary` JSON (`k6.json`, etc.)
/// 2. 1-level map of `name -> K6Summary`
/// 3. 2-level nested map of `mode -> workload -> K6Summary` (e.g. `local-smoke.json`)
pub fn parse_result_json(content: &str) -> Result<Vec<(Option<String>, K6Summary)>, String> {
    let value: serde_json::Value =
        serde_json::from_str(content).map_err(|e| format!("Invalid JSON: {e}"))?;

    let obj = value
        .as_object()
        .ok_or_else(|| "Expected a JSON object at top level".to_string())?;

    // Case 1: Direct K6Summary (has `operations` or `workload` + `phase`)
    if obj.contains_key("operations") || (obj.contains_key("workload") && obj.contains_key("phase")) {
        let summary: K6Summary = serde_json::from_value(value)
            .map_err(|e| format!("Failed to parse k6 summary: {e}"))?;
        return Ok(vec![(None, summary)]);
    }

    // Case 2: 1-level map of name -> K6Summary
    let mut entries = Vec::new();
    let is_one_level = obj.values().any(|v| {
        v.as_object()
            .is_some_and(|inner| inner.contains_key("operations"))
    });
    if is_one_level {
        for (key, val) in obj {
            if val.as_object().is_some_and(|inner| inner.contains_key("operations")) {
                let summary: K6Summary = serde_json::from_value(val.clone())
                    .map_err(|e| format!("Failed to parse entry '{key}': {e}"))?;
                entries.push((Some(key.clone()), summary));
            }
        }
        if !entries.is_empty() {
            return Ok(entries);
        }
    }

    // Case 3: 2-level nested map of mode -> workload -> K6Summary (e.g. local-smoke.json)
    for (mode, mode_val) in obj {
        if let Some(workloads) = mode_val.as_object() {
            for (workload, workload_val) in workloads {
                if workload_val
                    .as_object()
                    .is_some_and(|inner| inner.contains_key("operations"))
                {
                    let summary: K6Summary = serde_json::from_value(workload_val.clone())
                        .map_err(|e| format!("Failed to parse '{mode}/{workload}': {e}"))?;
                    entries.push((Some(format!("{mode}/{workload}")), summary));
                }
            }
        }
    }

    if entries.is_empty() {
        return Err(
            "JSON does not look like a benchmark result (missing 'operations' field)".to_string(),
        );
    }

    Ok(entries)
}

/// Load a result JSON file from disk and return `(label, K6Summary)` pairs.
pub fn load_result_file(path: &Path) -> Result<Vec<(String, K6Summary)>, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let base_label = label_from_path(path);
    let parsed = parse_result_json(&content)?;

    Ok(parsed
        .into_iter()
        .map(|(sub, summary)| {
            let label = match sub {
                Some(s) => format!("{base_label} [{s}]"),
                None => base_label.clone(),
            };
            (label, summary)
        })
        .collect())
}

/// Compute percentage delta `(current - baseline) / baseline * 100.0`.
/// Returns `None` if `baseline` is zero or non-finite.
pub fn delta_percent(current: f64, baseline: f64) -> Option<f64> {
    if baseline == 0.0 || !baseline.is_finite() || !current.is_finite() {
        None
    } else {
        Some((current - baseline) / baseline * 100.0)
    }
}

/// Collect the sorted union of operation names across visible results.
pub fn collect_operations(results: &[&LoadedResult]) -> Vec<String> {
    let mut ops = std::collections::BTreeSet::new();
    for r in results {
        for name in r.summary.operations.keys() {
            ops.insert(name.clone());
        }
    }
    ops.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_K6_JSON: &str = r#"{
        "workload": "mixed",
        "phase": "measure",
        "seconds": 600,
        "seed": 20261202,
        "offered_rps": 100,
        "completed": 60000,
        "achieved_rps": 100.0,
        "unexpected_failure_rate": 0.0,
        "dropped_iterations": 0,
        "deliveries_per_post": null,
        "diagnostics": false,
        "operations": {
            "getTimeline": {
                "samples": 2000,
                "target_ms": 300,
                "latency_ms": { "avg": 3.5, "p(50)": 3.0, "p(95)": 11.0, "p(99)": 24.0, "max": 45.0 }
            },
            "getPost": {
                "samples": 1500,
                "target_ms": 100,
                "latency_ms": { "avg": 2.5, "p(50)": 2.0, "p(95)": 10.0, "p(99)": 110.0, "max": 130.0 }
            }
        }
    }"#;

    #[test]
    fn parses_direct_k6_summary() {
        let entries = parse_result_json(SAMPLE_K6_JSON).expect("should parse");
        assert_eq!(entries.len(), 1);
        let (sub, summary) = &entries[0];
        assert!(sub.is_none());
        assert_eq!(summary.workload, "mixed");
        assert_eq!(summary.phase, "measure");
        assert_eq!(summary.operations.len(), 2);
        assert_eq!(summary.operations["getTimeline"].p99_passes_target(), Some(true));
        assert_eq!(summary.operations["getPost"].p99_passes_target(), Some(false));
    }

    #[test]
    fn parses_nested_smoke_json() {
        let nested = format!(
            r#"{{ "read": {{ "mixed": {SAMPLE_K6_JSON} }}, "write": {{ "mixed": {SAMPLE_K6_JSON} }} }}"#
        );
        let entries = parse_result_json(&nested).expect("should parse nested");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].0.as_deref(), Some("read/mixed"));
        assert_eq!(entries[1].0.as_deref(), Some("write/mixed"));
    }

    #[test]
    fn derives_distinguishable_labels() {
        assert_eq!(
            label_from_path(Path::new("/tmp/run-axum/k6.json")),
            "run-axum/k6"
        );
        assert_eq!(
            label_from_path(Path::new("/tmp/read-laravel-orm.json")),
            "read-laravel-orm"
        );
    }

    #[test]
    fn computes_delta_percent_safely() {
        assert_eq!(delta_percent(110.0, 100.0), Some(10.0));
        assert_eq!(delta_percent(80.0, 100.0), Some(-20.0));
        assert_eq!(delta_percent(10.0, 0.0), None);
    }

    #[test]
    fn collects_union_of_operations() {
        let s1 = parse_result_json(SAMPLE_K6_JSON).unwrap().pop().unwrap().1;
        let mut s2 = s1.clone();
        s2.operations.insert(
            "createPost".to_string(),
            OperationStats {
                samples: 10,
                target_ms: 200.0,
                latency_ms: PercentileStats::default(),
                queries: None,
                pool_wait_estimate_us: None,
            },
        );
        let r1 = LoadedResult {
            id: 1,
            label: "a".into(),
            color_index: 0,
            visible: true,
            summary: s1,
        };
        let r2 = LoadedResult {
            id: 2,
            label: "b".into(),
            color_index: 1,
            visible: true,
            summary: s2,
        };
        let ops = collect_operations(&[&r1, &r2]);
        assert_eq!(ops, vec!["createPost", "getPost", "getTimeline"]);
    }
}
