use aura_domain_common::{ArtifactId, MemoryId};
use aura_memory_domain::{GraphListRequest, GraphNeighborsRequest};
use serde_json::json;

#[test]
fn canvas_page_sizes_match_the_published_wire_bounds_on_both_routes() {
    let session = json!({"subscription_id": ArtifactId::new(), "scope_epoch": "1"});
    let node = json!({"kind": "global", "memory_id": MemoryId::new()});
    for (limit, valid) in [(1, true), (128, true), (0, false), (129, false)] {
        let list = json!({"session": session, "graph_revision": "2", "limit": limit});
        let mut neighbors = list.clone();
        neighbors["node"] = node.clone();
        assert_eq!(
            (
                serde_json::from_value::<GraphListRequest>(list).is_ok(),
                serde_json::from_value::<GraphNeighborsRequest>(neighbors).is_ok(),
            ),
            (valid, valid),
            "requested page size {limit}",
        );
    }
}
