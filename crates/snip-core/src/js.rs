//! Sandboxed JavaScript for output file name templates and segment expressions, the Rust counterpart of
//! LosslessCut's `worker/eval.ts`: `Function("with (this) { return (code) }").call(context)`, run by boa with
//! no host functions, so the code can only compute.

use boa_engine::{Context, Source, Script};
use serde_json::Value;

/// Evaluates `code` with the keys of `context` in scope, as LosslessCut's `safeishEval` does.
/// The result is JSON; `undefined` results are `None`.
pub fn safeish_eval(code: &str, context: &Value) -> Result<Option<Value>, String> {
    // Both the context and the code travel as JSON string literals, so quotes and newlines inside them
    // cannot end the literal.
    let context = serde_json::to_string(&context).map_err(|e| e.to_string())?;
    // Quote the JSON text so it is a JS string literal.
    let context = serde_json::to_string(&context).map_err(|e| e.to_string())?;
    let code = serde_json::to_string(code).map_err(|e| e.to_string())?;
    let source = format!(
        "(function () {{
          const context = JSON.parse({context});
          const fn = new Function(`with (this) {{ return (${{{code}}}); }}`);
          let result;
          try {{ result = fn.call(context); }} catch (e) {{ return {{ error: `${{e}}` }}; }}
          return {{ data: result === undefined ? null : JSON.stringify(result) }};
        }})()"
    );
    let mut ctx = Context::default();
    let result = Script::parse(Source::from_bytes(&source), None, &mut ctx)
        .map_err(|e| e.to_string())?
        .evaluate(&mut ctx)
        .map_err(|e| format!("safeishEval error: {e}"))?;
    let obj = result.as_object().ok_or("safeishEval returned nothing")?;
    let error = obj.get(boa_engine::js_string!("error"), &mut ctx).map_err(|e| e.to_string())?;
    if !error.is_undefined() {
        return Err(error.to_string(&mut ctx).map_err(|e| e.to_string())?.to_std_string_escaped());
    }
    let data = obj.get(boa_engine::js_string!("data"), &mut ctx).map_err(|e| e.to_string())?;
    if data.is_null() {
        return Ok(None);
    }
    let json = data.to_string(&mut ctx).map_err(|e| e.to_string())?.to_std_string_escaped();
    serde_json::from_str(&json).map(Some).map_err(|e| e.to_string())
}

/// `safeishEval` for code that must produce a string (templates): LosslessCut throws
/// "Expression did not lead to a string" otherwise.
pub fn eval_string(code: &str, context: &Value) -> Result<String, EvalError> {
    match safeish_eval(code, context) {
        Ok(Some(Value::String(s))) => Ok(s),
        Ok(_) => Err(EvalError::NotAString),
        Err(e) => Err(EvalError::Js(e)),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvalError {
    /// The expression evaluated, but not to a string.
    NotAString,
    /// The expression threw or did not parse.
    Js(String),
}

impl EvalError {
    /// LosslessCut shows `err.message`, which is this text.
    pub fn message(&self) -> String {
        match self {
            EvalError::NotAString => "Expression did not lead to a string".into(),
            EvalError::Js(e) => e.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn templates_evaluate_like_javascript() {
        let ctx = json!({ "FILENAME": "a b", "CUT_FROM_NUM": 1.5, "FILES": [{"name": "x", "size": 10}], "SEG_TAGS": {"a": "b", "A": "b"} });
        let out = eval_string("`${FILENAME}-${CUT_FROM_NUM.toFixed(2)}-${FILES.map(f => f.name).join('+')}-${SEG_TAGS.A}`", &ctx).unwrap();
        assert_eq!(out, "a b-1.50-x-b");
        assert_eq!(eval_string("`x`", &json!({})).unwrap(), "x");
        assert_eq!(eval_string("1", &json!({})), Err(EvalError::NotAString));
        assert!(matches!(eval_string("nope.", &json!({})), Err(EvalError::Js(_))));
        assert_eq!(safeish_eval("undefined", &json!({})).unwrap(), None);
        assert_eq!(safeish_eval("[1,2]", &json!({})).unwrap(), Some(json!([1, 2])));
    }
}
