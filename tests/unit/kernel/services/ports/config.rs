use super::*;

#[test]
fn test_lsp_input_timing_serde_aliases() {
    #[derive(serde::Deserialize)]
    struct Wrapper {
        editor: EditorConfig,
    }

    let data = r#"{
      "editor": {
        "lspInputTiming": {
          "boundaryChars": ",.;",
          "boundaryImmediate": false,
          "identifierDebounceMs": {
            "completion": 11,
            "inlay_hints": 33,
            "folding_range": 44
          },
          "deleteDebounceMs": {
            "completion": 55,
            "inlay_hints": 77,
            "folding_range": 88
          }
        }
      }
    }"#;

    let parsed: Wrapper = serde_json::from_str(data).expect("parse settings");
    let timing = parsed.editor.lsp_input_timing;
    assert_eq!(timing.boundary_chars, ",.;");
    assert!(!timing.boundary_immediate);
    assert_eq!(timing.identifier_debounce_ms.completion, 11);
    assert_eq!(timing.identifier_debounce_ms.inlay_hints, 33);
    assert_eq!(timing.identifier_debounce_ms.folding_range, 44);
    assert_eq!(timing.delete_debounce_ms.completion, 55);
    assert_eq!(timing.delete_debounce_ms.inlay_hints, 77);
    assert_eq!(timing.delete_debounce_ms.folding_range, 88);
}

#[test]
fn test_show_indent_guides_can_be_configured_from_settings_json() {
    #[derive(serde::Deserialize)]
    struct Wrapper {
        editor: EditorConfig,
    }

    let snake_case = r#"{
      "editor": {
        "show_indent_guides": false
      }
    }"#;
    let parsed: Wrapper = serde_json::from_str(snake_case).expect("parse settings snake_case");
    assert!(!parsed.editor.show_indent_guides);

    let camel_case = r#"{
      "editor": {
        "showIndentGuides": false
      }
    }"#;
    let parsed: Wrapper = serde_json::from_str(camel_case).expect("parse settings camelCase");
    assert!(!parsed.editor.show_indent_guides);
}

#[test]
fn unmentioned_lsp_hover_options_keep_their_defaults() {
    let parse = |data| {
        serde_json::from_str::<EditorConfig>(data)
            .unwrap()
            .lsp_hover
    };

    let hover = parse(r#"{ "lsp_hover": { "definition_max_lines": 256 } }"#);
    assert!(hover.show_definition_source);
    assert_eq!(hover.definition_max_lines, 256);

    let hover = parse(r#"{ "lspHover": { "showDefinitionSource": false } }"#);
    assert!(!hover.show_definition_source);
    assert_eq!(hover.definition_max_lines, 400);
    assert_eq!(hover.delay().as_millis(), 1000);

    let hover = parse(r#"{ "lspHover": { "delayMs": 0 } }"#);
    assert_eq!(hover.delay().as_millis(), 100);
}
