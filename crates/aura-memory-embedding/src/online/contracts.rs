use super::*;
use aura_model_domain::embedding_capability;

#[test]
fn capabilities_drive_dimensions_and_reorder_response() {
    let openai =
        embedding_capability("openai", "text-embedding-3-small").expect("fixture operation");
    let ali = embedding_capability("alibaba-cn", "qwen3.7-text-embedding-flash")
        .expect("fixture operation");
    assert!(openai.dimensions.permits(512));
    assert!(!ali.dimensions.permits(512));
    let response =
        br#"{"data":[{"index":1,"embedding":[0.0,1.0]},{"index":0,"embedding":[1.0,0.0]}]}"#;
    let vectors = embedding_response(response, openai, "text-embedding-3-small", 2, Some(2))
        .expect("fixture operation");
    assert_eq!(vectors.vectors, vec![vec![1.0, 0.0], vec![0.0, 1.0]]);
}
