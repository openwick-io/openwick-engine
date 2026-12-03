//! WebAssembly bindings. The same engine that runs on Openwick's servers runs in the browser here, so anyone can
//! backtest locally.
//!
//! The interface is JSON in, JSON out, so it works unchanged from any host:
//!
//! * `run(source, inputJson) -> resultJson` where `inputJson` is a `RunInput` and the result a `RunResult`.
//! * `compile(source) -> resultJson` where the result is `{"ok":true}` or `{"ok":false,"error":{message,line}}`.
//! * `version() -> string`.
//!
//! Failures (bad JSON, script errors, limits) are reported inside the result JSON, never thrown.
use openwick_script::{Limits, RunInput, RunResult, ScriptError};
use wasm_bindgen::prelude::*;

/// Pure-Rust entry point behind [`run`] (also used by the native tests).
pub fn run_json(source: &str, input_json: &str) -> String {
    let result = match serde_json::from_str::<RunInput>(input_json) {
        Ok(input) => openwick_script::run_in_current_thread(source, &input, &Limits::default()),
        Err(_) => RunResult::failed(
            0,
            ScriptError::new("Invalid run input (expected a RunInput JSON object)", None),
        ),
    };
    serde_json::to_string(&result).unwrap_or_else(|_| {
        r#"{"bars":0,"duration_ms":0,"logs":[],"signals":[],"plots":[],"hlines":[],"error":{"message":"Internal engine error","line":null}}"#.to_string()
    })
}

/// Pure-Rust entry point behind [`compile`].
pub fn compile_json(source: &str) -> String {
    match openwick_script::compile_in_current_thread(source) {
        Ok(()) => r#"{"ok":true}"#.to_string(),
        Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
    }
}

/// Runs a script. `input_json` is a `RunInput`; returns a `RunResult` as JSON.
#[wasm_bindgen]
pub fn run(source: &str, input_json: &str) -> String {
    run_json(source, input_json)
}

/// Validates a script without running it.
#[wasm_bindgen]
pub fn compile(source: &str) -> String {
    compile_json(source)
}

/// Version of the engine.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_in_json_out() {
        let input = r#"{"bars":[{"t":0,"o":1,"h":2,"l":0.5,"c":1.5,"v":1},{"t":1,"o":1,"h":2,"l":0.5,"c":2.5,"v":1}],"kind":"indicator"}"#;
        let r: RunResult = serde_json::from_str(&run_json("plot('c', close)", input)).unwrap();
        assert!(r.error.is_none());
        assert_eq!(r.plots[0].points.len(), 2);
        let bad: RunResult = serde_json::from_str(&run_json("x", "nope")).unwrap();
        assert!(bad.error.unwrap().message.contains("Invalid run input"));
        assert_eq!(compile_json("x = 1"), r#"{"ok":true}"#);
        assert!(compile_json("x = (").contains(r#""ok":false"#));
    }
}
