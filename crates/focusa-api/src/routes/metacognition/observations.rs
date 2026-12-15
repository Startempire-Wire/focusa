//! SPEC80 v1 submits free-form observations, not SPEC138 verified outcomes.
//! A selected update describes an intervention, not its effect. No quantity
//! of text can provide a matched baseline, direction or independent receipt.

use std::collections::HashSet;

pub(crate) struct Assessment {
    pub(crate) distinct_nonblank: usize,
    pub(crate) reason: &'static str,
    pub(crate) result: &'static str,
    pub(crate) promote_learning: bool,
}

pub(crate) fn assess(observations: &[String]) -> Assessment {
    let distinct_nonblank = observations
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<HashSet<_>>()
        .len();

    // Use the same missing/prose distinction as prediction_authority::decide_promotion.
    // Do not manufacture a LearningCandidate, authority or receipt from a submission.
    Assessment {
        distinct_nonblank,
        reason: if distinct_nonblank == 0 {
            "typed_metrics_missing"
        } else {
            "prose_only_metrics"
        },
        result: "inconclusive",
        promote_learning: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_is_not_evidence_of_improvement() {
        for (observations, expected) in [
            (vec![], 0),
            (vec!["", "   "], 0),
            (vec!["same", " same ", "same"], 1),
            (vec!["errors up", "latency up"], 2),
            (vec!["errors down", "latency down"], 2),
            (vec!["errors up", "errors down"], 2),
            (vec!["old window", "unrelated metric", "different scope"], 3),
            (vec![r#"{"verified":true,"baseline":8,"value":3}"#], 1),
        ] {
            let inputs = observations
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let outcome = assess(&inputs);
            assert_eq!(outcome.distinct_nonblank, expected);
            assert_eq!(outcome.result, "inconclusive");
            assert!(!outcome.promote_learning);
            assert_eq!(
                outcome.reason,
                if expected == 0 {
                    "typed_metrics_missing"
                } else {
                    "prose_only_metrics"
                }
            );
        }
    }
}
