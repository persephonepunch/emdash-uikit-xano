// Circuit breaker for runs that write to a channel (the Shopify sync today; Google and
// Amazon writers later). A refused record is normal; a large share of one run refused is a
// systemic fault (a broken export, a changed API, a mapping error) and the run must send
// nothing, alert, and stay stopped until a person has looked and reset it.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Breaker {
    /// Trip when more than this share of a run fails (0.0 to 1.0).
    pub max_failure_share: f64,
    /// Below this many items a run never trips: two failures out of three is not a pattern.
    pub min_batch: usize,
}

impl Default for Breaker {
    fn default() -> Self { Breaker { max_failure_share: 0.2, min_batch: 5 } }
}

impl Breaker {
    /// From settings; anything missing or out of range falls back to the default.
    pub fn from_settings(share: Option<&str>, min_batch: Option<&str>) -> Breaker {
        let d = Breaker::default();
        let share = share.and_then(|s| s.trim().parse::<f64>().ok()).filter(|s| (0.0..1.0).contains(s)).unwrap_or(d.max_failure_share);
        let min_batch = min_batch.and_then(|s| s.trim().parse::<usize>().ok()).filter(|n| *n >= 1).unwrap_or(d.min_batch);
        Breaker { max_failure_share: share, min_batch }
    }

    /// Does this many failures out of this many items trip it?
    pub fn trips(&self, failed: usize, total: usize) -> bool {
        total >= self.min_batch && total > 0 && (failed as f64) / (total as f64) > self.max_failure_share
    }
}

/// What is stored while the breaker is open, and sent to Xano.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Trip {
    pub scope: String,
    /// "prepare" (nothing was written) or "apply" (stopped part-way; what was written is recorded)
    pub phase: String,
    pub failed: usize,
    pub total: usize,
    pub threshold: f64,
    /// Up to five distinct reasons, for whoever looks first.
    pub reasons: Vec<String>,
    pub tripped_at_ms: u64,
}

pub fn sample_reasons(reasons: &[String], n: usize) -> Vec<String> {
    let mut seen = BTreeSet::new();
    reasons.iter().filter(|r| seen.insert(r.chars().take(200).collect::<String>()))
        .take(n).map(|r| r.chars().take(200).collect()).collect()
}
