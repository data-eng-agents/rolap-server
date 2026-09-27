//! OLAP IR normalization for snapshots (Phase 2 Step 2.2).
//!
//! Serializes the tree to pretty JSON. The IR carries no timestamps,
//! UUIDs, or generated IDs — spans are deterministic byte offsets — so
//! normalization is currently the identity serialization. Kept as a
//! function (not a direct `serde_json` call) so future non-determinism
//! has one redaction seam; see `SPEC.md` §1.6.

use super::olap::OlapIr;

/// Normalize an OLAP IR tree for golden-file comparison.
pub fn normalize_ir(ir: &OlapIr) -> String {
    serde_json::to_string_pretty(ir).expect("OLAP IR must serialize")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_is_deterministic() {
        let ir = OlapIr::CubeScan {
            cube: "Sales".to_string(),
            role: Some("RegionalManager".to_string()),
        };
        assert_eq!(normalize_ir(&ir), normalize_ir(&ir));
        assert!(normalize_ir(&ir).contains("Sales"));
    }
}
