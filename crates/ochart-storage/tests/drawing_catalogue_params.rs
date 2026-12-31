//! Forward-compatible workspace round-trip for every catalogue tool id and drawing parameter.

use ochart_storage::{Drawing, DrawingAnchor, DrawingStyle, WorkspaceDocument};

#[test]
fn legacy_and_catalogue_tool_ids_round_trip_through_workspace_json() {
    let ids = [
        "trend_line",
        "ray",
        "horizontal_line",
        "vertical_line",
        "rectangle",
        "fibonacci",
        "text",
        "measure",
        "circle",
        "path",
        "brush",
        "long_position",
        "short_position",
        "eraser",
        "info_line",
        "extended_line",
        "trend_angle",
        "horizontal_ray",
        "crossline",
        "parallel_channel",
        "regression_trend",
        "flat_top_bottom",
        "disjoint_channel",
        "pitchfork",
        "schiff_pitchfork",
        "modified_schiff_pitchfork",
        "inside_pitchfork",
        "trend_based_fib_extension",
        "fib_channel",
        "fib_time_zone",
        "fib_speed_resistance_fan",
        "trend_based_fib_time",
        "fib_circles",
        "fib_spiral",
        "fib_speed_resistance_arcs",
        "fib_wedge",
        "pitchfan",
        "gann_box",
        "gann_square_fixed",
        "gann_square",
        "gann_fan",
        "xabcd_pattern",
        "cypher_pattern",
        "head_and_shoulders",
        "abcd_pattern",
        "triangle_pattern",
        "three_drives_pattern",
        "elliott_impulse",
        "elliott_correction",
        "elliott_triangle",
        "elliott_double_combo",
        "elliott_triple_combo",
        "cyclic_lines",
        "time_cycles",
        "sine_line",
        "position_forecast",
        "bars_pattern",
        "ghost_feed",
        "sector",
        "anchored_vwap",
        "fixed_range_volume_profile",
        "anchored_volume_profile",
        "price_range",
        "date_range",
        "date_and_price_range",
        "long_call",
        "short_put",
        "long_put",
        "short_call",
        "highlighter",
        "arrow_marker",
        "arrow",
        "arrow_mark_up",
        "arrow_mark_down",
        "rotated_rectangle",
        "ellipse",
        "polyline",
        "triangle",
        "arc",
        "curve",
        "double_curve",
        "note",
        "price_note",
        "pin",
        "table",
        "callout",
        "comment",
        "price_label",
        "signpost",
        "flag_mark",
        "image",
        "post",
        "idea",
        "icon",
    ];
    let mut doc = WorkspaceDocument::default();
    for (index, tool) in ids.iter().enumerate() {
        doc.drawings.push(Drawing {
            id: format!("d{index}"),
            tool: (*tool).to_owned(),
            anchors: vec![
                DrawingAnchor {
                    time_ms: 60_000,
                    price: 100.0,
                },
                DrawingAnchor {
                    time_ms: 120_000,
                    price: 104.0,
                },
            ],
            style: DrawingStyle::default(),
            params: [("levels".to_owned(), "0.382,0.618".to_owned())]
                .into_iter()
                .collect(),
            ..Drawing::default()
        });
    }
    doc.validate().expect("catalogue document valid");
    let json = serde_json::to_vec(&doc).expect("serialize");
    let loaded: WorkspaceDocument = serde_json::from_slice(&json).expect("deserialize");
    loaded.validate().expect("loaded catalogue document valid");
    assert_eq!(loaded.drawings.len(), ids.len());
    for (index, tool) in ids.iter().enumerate() {
        assert_eq!(loaded.drawings[index].tool, *tool);
        assert_eq!(loaded.drawings[index].anchors[1].time_ms, 120_000);
        assert_eq!(
            loaded.drawings[index]
                .params
                .get("levels")
                .map(String::as_str),
            Some("0.382,0.618")
        );
    }
}

#[test]
fn missing_params_field_defaults_to_empty_and_forward_compatible_values_survive() {
    let legacy = r#"{
        "schema_version": 1,
        "drawings": [{
            "id": "old",
            "tool": "parallel_channel",
            "anchors": [{"time_ms": 1000, "price": 10.0}]
        }]
    }"#;
    let parsed: WorkspaceDocument = serde_json::from_str(legacy).expect("legacy document loads");
    assert!(parsed.drawings[0].params.is_empty());
    let mut doc = parsed;
    doc.drawings[0]
        .params
        .insert("strike".to_owned(), "42000".to_owned());
    doc.drawings[0]
        .params
        .insert("show_midline".to_owned(), "true".to_owned());
    let json = serde_json::to_vec(&doc).expect("serialize");
    let reloaded: WorkspaceDocument = serde_json::from_slice(&json).expect("deserialize");
    assert_eq!(reloaded.drawings[0].params.len(), 2);
    assert_eq!(
        reloaded.drawings[0]
            .params
            .get("strike")
            .map(String::as_str),
        Some("42000")
    );
}

#[test]
fn malformed_params_are_rejected_by_validation() {
    let mut doc = WorkspaceDocument::default();
    doc.drawings.push(Drawing {
        id: "bad".into(),
        tool: "gann_box".into(),
        params: [("bad key!".to_owned(), "1".to_owned())]
            .into_iter()
            .collect(),
        ..Drawing::default()
    });
    assert!(doc.validate().is_err());
    doc.drawings[0].params.clear();
    doc.drawings[0]
        .params
        .insert("x".repeat(65), "1".to_owned());
    assert!(doc.validate().is_err());
}
