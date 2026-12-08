use super::{GraphCounter, GraphNodeId, GraphSession};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MAX_PLACES: usize = 512;
const COORDINATE_LIMIT: f64 = 1.0e12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphPoint {
    pub x: f64,
    pub y: f64,
}

impl GraphPoint {
    pub fn is_valid(self) -> bool {
        self.x.abs() <= COORDINATE_LIMIT && self.y.abs() <= COORDINATE_LIMIT
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphPosition {
    pub x: f64,
    pub y: f64,
    pub pin_revision: GraphCounter,
    /// The user put it here; otherwise it is at its home.
    pub placed: bool,
    /// The user fixed it here: dragging a linked memory does not move it.
    pub fixed: bool,
    /// Where the automatic layout has it, wherever it is shown.
    pub home: GraphPoint,
}

impl Default for GraphPosition {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            pin_revision: GraphCounter::new(0),
            placed: false,
            fixed: false,
            home: GraphPoint::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend(
    "if" = {"properties": {"fixed": {"const": true}}, "required": ["fixed"]},
    "then" = {"properties": {"at": {"type": "object"}}, "required": ["at"]}
))]
pub struct GraphPlace {
    pub node: GraphNodeId,
    pub expected_pin_revision: GraphCounter,
    /// None puts it back at its home.
    pub at: Option<GraphPoint>,
    pub fixed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphPlaceRequest {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    #[schemars(length(min = 1, max = MAX_PLACES))]
    #[serde(deserialize_with = "deserialize_places")]
    pub places: Vec<GraphPlace>,
}

impl GraphPlaceRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        validate_places(&self.places)
    }
}

fn deserialize_places<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<GraphPlace>, D::Error> {
    let places = Vec::deserialize(deserializer)?;
    validate_places(&places).map_err(serde::de::Error::custom)?;
    Ok(places)
}

fn validate_places(places: &[GraphPlace]) -> Result<(), &'static str> {
    if !(1..=MAX_PLACES).contains(&places.len()) {
        return Err("canvas placement batch must have between 1 and 512 circles");
    }
    let mut nodes = BTreeSet::new();
    for place in places {
        if !nodes.insert(place.node) {
            return Err("canvas placement batch repeats a circle");
        }
        if !place.at.map_or(!place.fixed, GraphPoint::is_valid) {
            return Err("canvas placement has invalid coordinates or fixes a circle at its home");
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphPlaced {
    pub node: GraphNodeId,
    pub position: GraphPosition,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphPlaceResult {
    pub session: GraphSession,
    #[schemars(length(min = 1, max = MAX_PLACES))]
    pub places: Vec<GraphPlaced>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_domain_common::{ArtifactId, MemoryId};
    use serde_json::{Value, json};

    fn batch(size: usize) -> Value {
        let places: Vec<_> = (0..size)
            .map(|i| {
                let memory_id = MemoryId::from_bytes((i as u128).to_be_bytes());
                json!({
                    "node": GraphNodeId::Global { memory_id },
                    "expected_pin_revision": "9007199254740993",
                    "at": {"x": 12.25, "y": -3.0},
                    "fixed": true,
                })
            })
            .collect();
        json!({
            "session": GraphSession {
                subscription_id: ArtifactId::new(),
                scope_epoch: GraphCounter::new(1),
            },
            "graph_revision": "4",
            "places": places,
        })
    }

    #[test]
    fn placement_serde_preserves_precise_revisions_and_accepts_both_batch_bounds() {
        for size in [1, 512] {
            let wire = batch(size);
            let request: GraphPlaceRequest = serde_json::from_value(wire.clone()).expect("batch");
            assert_eq!(request.places.len(), size);
            assert_eq!(request.places[0].expected_pin_revision.value(), 9_007_199_254_740_993);
            assert_eq!(serde_json::to_value(request).expect("wire form"), wire);
        }
        let mut reset = batch(1);
        reset["places"][0]["at"] = Value::Null;
        reset["places"][0]["fixed"] = json!(false);
        let request: GraphPlaceRequest = serde_json::from_value(reset).expect("reset");
        assert!(request.places[0].at.is_none());
    }

    #[test]
    fn placement_serde_rejects_invalid_requests() {
        let mut duplicate = batch(2);
        duplicate["places"][1]["node"] = duplicate["places"][0]["node"].clone();
        duplicate["places"][1]["fixed"] = json!(false);

        let mut reset_fixed = batch(1);
        reset_fixed["places"][0]["at"] = Value::Null;

        let mut huge = batch(1);
        huge["places"][0]["at"]["x"] = json!(COORDINATE_LIMIT + 1.0);

        let mut extra = batch(1);
        extra["places"][0]["pinned"] = json!(true);

        for invalid in [batch(0), batch(513), duplicate, reset_fixed, huge, extra] {
            assert!(serde_json::from_value::<GraphPlaceRequest>(invalid).is_err());
        }
    }
}
