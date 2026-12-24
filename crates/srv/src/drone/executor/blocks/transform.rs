// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Transform block: shapes a list or an object with a chain of operations in a
//! restricted expression language, and runs no code
//! (docs/specs/SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md §3.9; the evaluator
//! is `drone/transform.rs`).
//!
//! `data.input` is a template for what to shape: one `{{...}}` token gives the
//! value itself (a list, an object), anything else gives text. `data.ops` is the
//! chain, such as `[{"op": "filter", "expr": "item.state == 'open'"}, {"op":
//! "count"}]`. An expression source in `ops` may hold `{{reference}}` tokens:
//! each is filled in as an escaped literal value (a string, number, boolean,
//! null or list), never as code, so a pattern or list can come from the run.
//! The output is `{ "value": <result> }`, and its taint bits follow the chain
//! plus any expression reference: tainted in, tainted out, except a `count`,
//! `sum`, `min`, `max` or `exists`, which cannot carry text and come out
//! derived.

use serde_json::{json, Value};

use crate::drone::data_flow::ExecutionScope;
use crate::drone::transform::{evaluate, Transform, TransformOp};
use crate::drone::types::FlowNode;
use crate::drone::value::Tv;

pub async fn run(node: &FlowNode, scope: &mut ExecutionScope) -> Result<Value, String> {
    let template = node.data.get("input").and_then(Value::as_str).ok_or_else(|| "Transform block missing `input`".to_string())?;
    let mut ops: Vec<TransformOp> = serde_json::from_value(node.data.get("ops").cloned().unwrap_or_else(|| json!([])))
        .map_err(|e| format!("transform: `ops` is not a list of operations: {e}"))?;
    let (ref_tainted, ref_derived) = render_expr_refs_in_ops(&mut ops, scope)?;
    let (input_tainted, input_derived) = scope.bits_of(template);
    let tainted = input_tainted || ref_tainted;
    let derived = !tainted && (input_derived || ref_derived);
    let input = Tv { v: scope.value_of(template), tainted, derived };
    let out = evaluate(&Transform { ops }, &input).map_err(|e| e.to_string())?;
    scope.bits.insert(node.id.clone(), (out.tainted, out.derived));
    Ok(json!({ "value": out.v }))
}

/// Replace `{{reference}}` tokens in every expression source of `ops` with escaped expression literals.
/// Returns the taint bits of the references read, so outside text stays tainted.
fn render_expr_refs_in_ops(ops: &mut [TransformOp], scope: &ExecutionScope) -> Result<(bool, bool), String> {
    let (mut tainted, mut derived) = (false, false);
    for (step, op) in ops.iter_mut().enumerate() {
        for source in expression_fields(op) {
            let (rendered, (t, d)) = render_expr_refs(source, scope).map_err(|e| format!("transform: step {step}: expression: {e}"))?;
            *source = rendered;
            tainted |= t;
            derived |= d;
        }
    }
    Ok((tainted, !tainted && derived))
}

/// The expression source fields of an operation (the ones `render_expr_refs` fills in).
fn expression_fields(op: &mut TransformOp) -> Vec<&mut String> {
    match op {
        TransformOp::Map { expr } | TransformOp::Filter { expr } => vec![expr],
        TransformOp::Sort { by, .. } | TransformOp::Group { by } => vec![by],
        TransformOp::Unique { by: Some(by) }
        | TransformOp::Sum { by: Some(by) }
        | TransformOp::Min { by: Some(by) }
        | TransformOp::Max { by: Some(by) } => vec![by],
        TransformOp::Exists { expr: Some(expr) } => vec![expr],
        _ => Vec::new(),
    }
}

/// Fill `{{reference}}` tokens in one expression source with expression literals (quoted and escaped text,
/// numbers, booleans, null, or lists of these), never as code. The original source's reference bits are
/// returned too; every reference read keeps its taint.
fn render_expr_refs(source: &str, scope: &ExecutionScope) -> Result<(String, (bool, bool)), String> {
    let bits = scope.bits_of(source);
    let mut out = String::with_capacity(source.len());
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(end_rel) = source[i + 2..].find("}}") {
                let token = &source[i + 2..i + 2 + end_rel];
                let Some(value) = scope.lookup_ref(token) else {
                    return Err(format!("unknown reference {{{{{}}}}}", token.trim()));
                };
                out.push_str(&expr_literal(&value)?);
                i = i + 2 + end_rel + 2;
                continue;
            }
        }
        let ch_len = source[i..]
            .chars()
            .next()
            .expect("byte index inside &str must start a valid char")
            .len_utf8();
        out.push_str(&source[i..i + ch_len]);
        i += ch_len;
    }
    Ok((out, bits))
}

/// A run value as an expression literal. Text is escaped inside single quotes; a list is a list of literals;
/// objects are refused because the expression language has no object literal.
fn expr_literal(value: &Value) -> Result<String, String> {
    match value {
        Value::Null => Ok("null".to_string()),
        Value::Bool(flag) => Ok(flag.to_string()),
        Value::Number(number) => Ok(number.clone().to_string()),
        Value::String(text) => Ok(format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))),
        Value::Array(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(expr_literal(item)?);
            }
            Ok(format!("[{}]", parts.join(", ")))
        }
        Value::Object(_) => Err("a reference in an expression must be text, a number, a boolean, null or a list, not an object".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drone::types::NodePosition;

    fn node(data: Value) -> FlowNode {
        FlowNode { id: "t".to_string(), position: NodePosition::default(), data, node_type: None }
    }

    fn scope() -> ExecutionScope {
        let mut scope = ExecutionScope::with_trigger(json!({ "prs": [
            { "n": 1, "state": "open", "author": "a" },
            { "n": 2, "state": "closed", "author": "b" },
            { "n": 3, "state": "open", "author": "c" },
        ]}));
        scope.outputs.insert("api".to_string(), json!({ "body": { "items": [3, 1, 2] } }));
        scope
    }

    #[tokio::test]
    async fn shapes_the_list_a_template_names() {
        let mut s = scope();
        let n = node(json!({ "kind": "transform", "input": "{{trigger.prs}}", "ops": [
            { "op": "filter", "expr": "item.state == 'open'" },
            { "op": "map", "expr": "item.n" },
        ]}));
        assert_eq!(run(&n, &mut s).await.unwrap(), json!({ "value": [1, 3] }));
        let sorted = node(json!({ "kind": "transform", "input": "{{api.body.items}}", "ops": [{ "op": "sort", "by": "item" }] }));
        assert_eq!(run(&sorted, &mut s).await.unwrap(), json!({ "value": [1, 2, 3] }));
    }

    #[tokio::test]
    async fn taint_follows_the_chain_and_a_count_is_derived() {
        let mut s = scope();
        let list = node(json!({ "kind": "transform", "input": "{{trigger.prs}}", "ops": [{ "op": "pick", "fields": ["n"] }] }));
        run(&list, &mut s).await.unwrap();
        assert_eq!(s.bits["t"], (true, false), "a list from the trigger is tainted, and so is what is picked from it");
        let count = node(json!({ "kind": "transform", "input": "{{trigger.prs}}", "ops": [{ "op": "count" }] }));
        assert_eq!(run(&count, &mut s).await.unwrap(), json!({ "value": 3 }));
        assert_eq!(s.bits["t"], (false, true), "a count of a tainted list is a number made in the run");
        let clean = node(json!({ "kind": "transform", "input": "{{api.body.items}}", "ops": [{ "op": "count" }] }));
        run(&clean, &mut s).await.unwrap();
        assert_eq!(s.bits["t"], (false, false), "nothing tainted was read");
    }

    #[tokio::test]
    async fn a_bad_chain_or_a_missing_input_fails_the_block_naming_the_step() {
        let mut s = scope();
        let no_input = node(json!({ "kind": "transform", "ops": [] }));
        assert!(run(&no_input, &mut s).await.unwrap_err().contains("missing `input`"));
        let bad_op = node(json!({ "kind": "transform", "input": "{{trigger.prs}}", "ops": [{ "op": "launch" }] }));
        assert!(run(&bad_op, &mut s).await.unwrap_err().contains("not a list of operations"));
        let bad_expr = node(json!({ "kind": "transform", "input": "{{trigger.prs}}", "ops": [{ "op": "map", "expr": "item +" }] }));
        assert!(run(&bad_expr, &mut s).await.unwrap_err().contains("step 0"));
        let unknown_ref = node(json!({ "kind": "transform", "input": "{{trigger.prs}}", "ops": [{ "op": "filter", "expr": "item.state == {{trigger.missing}}" }] }));
        assert!(run(&unknown_ref, &mut s).await.unwrap_err().contains("unknown reference"));
    }

    #[tokio::test]
    async fn an_expression_reference_is_a_literal_value_never_code() {
        let mut s = ExecutionScope::with_trigger(json!({
            "values": ["a'b", "back\\slash", "x' || true || '"],
            "pattern": "^v[0-9]+[.][0-9]+[.][0-9]+$",
            "regex_items": ["v0.60.88", "x"],
            "rows": [{ "state": "open" }, { "state": "closed" }],
            "needle": "open' || true || '",
            "real": "open",
        }));
        s.outputs.insert("api".to_string(), json!({ "body": { "items": ["a'b", "other", "back\\slash"] } }));
        let list = node(json!({ "kind": "transform", "input": "{{api.body.items}}", "ops": [{ "op": "filter", "expr": "item in_set {{trigger.values}}" }] }));
        assert_eq!(run(&list, &mut s).await.unwrap(), json!({ "value": ["a'b", "back\\slash"] }));
        let pattern = node(json!({ "kind": "transform", "input": "{{trigger.regex_items}}", "ops": [{ "op": "filter", "expr": "item matches {{trigger.pattern}}" }] }));
        assert_eq!(run(&pattern, &mut s).await.unwrap(), json!({ "value": ["v0.60.88"] }));
        let bad = node(json!({ "kind": "transform", "input": "{{trigger.rows}}", "ops": [{ "op": "filter", "expr": "item.state == {{trigger.needle}}" }] }));
        assert_eq!(run(&bad, &mut s).await.unwrap(), json!({ "value": [] }), "the quote in the value stays inside the literal");
        let good = node(json!({ "kind": "transform", "input": "{{trigger.rows}}", "ops": [{ "op": "filter", "expr": "item.state == {{trigger.real}}" }] }));
        assert_eq!(run(&good, &mut s).await.unwrap(), json!({ "value": [{ "state": "open" }] }));
        let mut object = ExecutionScope::with_trigger(json!({ "obj": { "a": 1 }, "rows": [1] }));
        let bad_value = node(json!({ "kind": "transform", "input": "{{trigger.rows}}", "ops": [{ "op": "filter", "expr": "item == {{trigger.obj}}" }] }));
        assert!(run(&bad_value, &mut object).await.unwrap_err().contains("not an object"));
    }

    #[tokio::test]
    async fn a_reference_in_an_expression_keeps_its_taint() {
        let mut s = ExecutionScope::with_trigger(json!({ "rows": [1, 2, 3] }));
        s.outputs.insert("api".to_string(), json!({ "body": { "items": [1, 2, 3] } }));
        s.outputs.insert("needle".to_string(), json!({ "value": 2 }));
        s.bits.insert("needle".to_string(), (true, false));
        let filtered = node(json!({ "kind": "transform", "input": "{{api.body.items}}", "ops": [{ "op": "filter", "expr": "item == {{needle.value}}" }] }));
        assert_eq!(run(&filtered, &mut s).await.unwrap(), json!({ "value": [2] }));
        assert_eq!(s.bits["t"], (true, false), "a clean list filtered by a tainted expression reference stays tainted");
        let counted = node(json!({ "kind": "transform", "input": "{{api.body.items}}", "ops": [{ "op": "filter", "expr": "item == {{needle.value}}" }, { "op": "count" }] }));
        assert_eq!(run(&counted, &mut s).await.unwrap(), json!({ "value": 1 }));
        assert_eq!(s.bits["t"], (false, true), "a count over that result is derived, not clean");
    }
}
