use super::*;

#[test]
fn only_complete_results_are_accepted() {
    assert!(completed(json!({"tools": []})).is_ok());
    assert!(completed(json!({"resultType": "complete"})).is_ok());
    assert!(matches!(
        completed(json!({"resultType": "input_required", "inputRequests": {}})),
        Err(McpError::InputRequired)
    ));
    assert!(matches!(
        completed(json!({"resultType": "mystery"})),
        Err(McpError::Protocol(_))
    ));
    assert!(matches!(
        completed(json!({"resultType": 5})),
        Err(McpError::Protocol(_))
    ));
}

#[test]
fn modern_requests_carry_the_required_meta() {
    let mut params = Map::new();
    params.insert("_meta".into(), json!({"progressToken": 4}));
    add_modern_meta(&mut params, version::MODERN, &ClientOptions::default());
    let meta_map = &params["_meta"];
    assert_eq!(meta_map[meta::PROTOCOL_VERSION], "2026-07-28");
    assert_eq!(meta_map[meta::CLIENT_CAPABILITIES], json!({}));
    assert_eq!(meta_map[meta::CLIENT_INFO]["name"], "AmericanAI");
    assert_eq!(meta_map["progressToken"], 4);
}
