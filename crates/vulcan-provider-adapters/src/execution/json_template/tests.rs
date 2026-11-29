//! Regression coverage for registered template forms and independent resource bounds.
//! 已注册模板形式与独立资源上限的回归覆盖。

use super::*;
use serde_json::json;

/// Verifies the closed template language renders every registered reusable form together.
/// 验证封闭模板语言可以组合渲染所有已注册的可复用形式。
#[test]
fn bounded_json_template_renders_nested_registered_forms() {
    // The source exercises body references, optional omission, array item scope, and enum lookup.
    // 来源同时覆盖正文引用、可选省略、数组项作用域与枚举查找。
    let source = json!({
        "prompt": "draw",
        "format": "jpg",
        "enabled": true,
        "rows": [
            {"name": "first", "url": "https://example.com/first"},
            {"name": "second", "url": "https://example.com/second"}
        ]
    });
    // The template combines model identity, map, enum, condition, concat, and optional reference forms.
    // 模板组合模型标识、数组映射、枚举、条件、拼接与可选引用形式。
    let template = json!({
        "model": {"$vulcan_model_id": true},
        "missing": {"$vulcan_ref": {"path": "/missing", "optional": true}},
        "mime": {
            "$vulcan_enum": {
                "path": "/format",
                "mapping": {"jpg": "image/jpeg", "png": "image/png"}
            }
        },
        "mode": {
            "$vulcan_if_equals": {
                "path": "/enabled",
                "equals": true,
                "then": "active",
                "otherwise": "inactive"
            }
        },
        "label": {
            "$vulcan_concat": [
                "prefix:",
                {"$vulcan_ref": {"path": "/prompt"}}
            ]
        },
        "fallback": {
            "$vulcan_coalesce": [
                {"$vulcan_ref": {"path": "/missing", "optional": true}},
                {"$vulcan_ref": {"path": "/prompt"}}
            ]
        },
        "present_only": {
            "$vulcan_if_present": {
                "path": "/prompt",
                "then": {"value": {"$vulcan_ref": {"path": "/prompt"}}}
            }
        },
        "absent_only": {
            "$vulcan_if_present": {
                "path": "/missing",
                "then": "must-not-render"
            }
        },
        "items": {
            "$vulcan_map": {
                "path": "/rows",
                "template": {
                    "title": {"$vulcan_ref": {"scope": "item", "path": "/name"}},
                    "url": {"$vulcan_ref": {"scope": "item", "path": "/url"}}
                }
            }
        },
        "combined_items": {
            "$vulcan_array_concat": [
                {"$vulcan_map": {"path": "/rows", "template": {"$vulcan_ref": {"scope": "item", "path": "/name"}}}},
                ["last"]
            ]
        }
    });

    // The rendered value is the exact provider-neutral wire shape.
    // 渲染值是精确的供应商无关 Wire 结构。
    let rendered = render_complete_json_template(&template, &source, "image-model", None)
        .expect("registered template forms should render");

    assert_eq!(
        rendered,
        json!({
            "model": "image-model",
            "mime": "image/jpeg",
            "mode": "active",
            "label": "prefix:draw",
            "fallback": "draw",
            "present_only": {"value": "draw"},
            "items": [
                {"title": "first", "url": "https://example.com/first"},
                {"title": "second", "url": "https://example.com/second"}
            ],
            "combined_items": ["first", "second", "last"]
        })
    );
}

/// Verifies template rendering fails closed on ambiguous reserved forms and excessive arrays.
/// 验证模板渲染会对含糊保留形式与超限数组保持失败关闭。
#[test]
fn bounded_json_template_rejects_ambiguous_forms_and_array_overflow() {
    // The ambiguous object mixes a registered form with an ordinary property.
    // 含糊对象把已注册形式与普通属性混在一起。
    let ambiguous = json!({
        "$vulcan_ref": {"path": "/value"},
        "extra": true
    });
    // The ambiguity error proves manifests cannot smuggle unvalidated sibling behavior.
    // 含糊错误证明 Manifest 无法夹带未经校验的同级行为。
    let ambiguity_error =
        render_complete_json_template(&ambiguous, &json!({"value": "ok"}), "model", None)
            .expect_err("ambiguous reserved form must fail");
    assert!(
        ambiguity_error.contains("only property"),
        "{ambiguity_error}"
    );

    // The source exceeds the fixed collection ceiling by exactly one item.
    // 来源数组恰好比固定集合上限多一个元素。
    let oversized_source = Value::Array(vec![Value::Null; JSON_TEMPLATE_MAX_ARRAY_ITEMS + 1]);
    // The map template is intentionally minimal so only the collection ceiling is exercised.
    // 映射模板刻意保持最小，以便只验证集合上限。
    let map_template = json!({
        "$vulcan_map": {
            "path": "",
            "template": {"$vulcan_ref": {"scope": "item", "path": ""}}
        }
    });
    // The overflow error is deterministic and occurs before allocating provider output.
    // 超限错误是确定性的，并在分配供应商输出前发生。
    let overflow_error =
        render_complete_json_template(&map_template, &oversized_source, "model", None)
            .expect_err("oversized source array must fail");
    assert!(overflow_error.contains("item limit"), "{overflow_error}");
}

/// Verifies template recursion and serialized output are bounded independently.
/// 验证模板递归深度与序列化输出大小分别受到硬限制。
#[test]
fn bounded_json_template_rejects_depth_and_output_overflow() {
    // The nested template starts from one scalar leaf.
    // 嵌套模板从一个标量叶节点开始。
    let mut deep_template = Value::Null;
    for _ in 0..=crate::provider_manifest::MAX_JSON_DEPTH {
        deep_template = Value::Array(vec![deep_template]);
    }
    // The depth error proves rendering cannot recurse beyond the manifest engine ceiling.
    // 深度错误证明渲染不会递归超过 Manifest 引擎上限。
    let depth_error = render_complete_json_template(&deep_template, &Value::Null, "model", None)
        .expect_err("deep template must fail");
    assert!(depth_error.contains("depth limit"), "{depth_error}");

    // The source string exceeds the final serialized-output ceiling after JSON encoding.
    // 来源字符串在 JSON 编码后超过最终序列化输出上限。
    let oversized_text = "x".repeat(JSON_TEMPLATE_MAX_OUTPUT_BYTES + 1);
    // The direct reference isolates the output-byte guard from collection and depth guards.
    // 直接引用将输出字节守卫与集合、深度守卫隔离。
    let output_template = json!({"$vulcan_ref": {"path": "/text"}});
    // The output error proves a small template cannot amplify an unbounded source value.
    // 输出错误证明小模板不能放大无界来源值。
    let output_error = render_complete_json_template(
        &output_template,
        &json!({"text": oversized_text}),
        "model",
        None,
    )
    .expect_err("oversized rendered output must fail");
    assert!(output_error.contains("byte limit"), "{output_error}");
}

/// Verifies one admitted occurrence is charged to the media budget while other bytes stay bounded.
/// 验证每个已准入实例仅计入一次媒体预算，其余字节继续受模板上限约束。
#[test]
fn json_template_budget_counts_only_admitted_data_url_occurrences() {
    // Use equal-length references to ensure length alone cannot grant an allowance.
    // 使用等长引用验证仅匹配长度无法获得上传额度。
    let admitted = format!(
        "data:image/png;base64,{}",
        "A".repeat(JSON_TEMPLATE_MAX_OUTPUT_BYTES)
    );
    // This value has the same prefix and length but no matching upload record.
    // 此值具有相同前缀与长度，但没有对应的上传记录。
    let unadmitted = format!(
        "data:image/png;base64,{}",
        "B".repeat(JSON_TEMPLATE_MAX_OUTPUT_BYTES)
    );
    // The budget represents one verified occurrence of the admitted reference.
    // 此预算表示该引用有一个经过验证的上传实例。
    let mut budget = InlineDataUrlBudget::default();
    budget.record(&admitted);
    // Projection may remap the upload to a different location in the wire body.
    // 投影可以将上传引用重映射至线上正文的其他位置。
    let template = json!({
        "images": [{"image_url": {"$vulcan_ref": {"path": "/source"}}}],
        "extra": {"$vulcan_ref": {"path": "/extra", "optional": true}}
    });
    // The source alone exceeds the generic template limit after encoding.
    // 单项来源编码后即超过通用模板上限。
    let source = json!({"source": admitted});
    assert!(render_complete_json_template(&template, &source, "model", None).is_err());
    // Rendering preserves admitted data unmodified.
    // 渲染时原样保留已准入的数据。
    let rendered = render_complete_json_template(&template, &source, "model", Some(&budget))
        .expect("one admitted upload must fit the template budget");
    assert!(
        rendered.pointer("/images/0/image_url") == source.get("source"),
        "the admitted upload must reach the projected field unchanged"
    );

    // A repeated or unrelated Data URL and a long text field still consume the template budget.
    // 重复或无关的 Data URL 以及超长文本仍计入模板预算。
    for extra in [
        json!(admitted),
        json!(unadmitted),
        json!("x".repeat(JSON_TEMPLATE_MAX_OUTPUT_BYTES)),
    ] {
        // Preserve the admitted reference so the test checks how extra bytes are counted.
        // 保留已准入的引用，以验证额外字节如何计量。
        let source_with_extra = json!({"source": admitted, "extra": extra});
        assert!(
            render_complete_json_template(&template, &source_with_extra, "model", Some(&budget))
                .is_err(),
            "extra template bytes must still be limited"
        );
    }
}
