//! WebAssembly bindings. The same engine that runs on Openwick's servers runs in the browser here, so anyone can
//! backtest locally.
//!
//! The interface is JSON in, JSON out, so it works unchanged from any host:
//!
//! * `run(source, inputJson) -> resultJson` where `inputJson` is a `RunInput` and the result a `RunResult`.
//! * `compile(source) -> resultJson` where the result is `{"ok":true}` or `{"ok":false,"error":{message,line}}`.
//! * `runProject(filesJson, inputJson) -> resultJson` and `compileProject(filesJson) -> resultJson`: the same for
//!   a multi-file project, where `filesJson` is a JSON object `{"main.star": "...", "lib/x.star": "..."}`. Errors
//!   additionally carry `file` (the failing project file) when the project has more than one file.
//! * `version() -> string`.
//!
//! Failures (bad JSON, script errors, limits) are reported inside the result JSON, never thrown.
use openwick_script::{Limits, Project, RunInput, RunResult, ScriptError};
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
    result_json(&result)
}

fn result_json(result: &RunResult) -> String {
    serde_json::to_string(result).unwrap_or_else(|_| {
        r#"{"bars":0,"duration_ms":0,"logs":[],"signals":[],"plots":[],"hlines":[],"error":{"message":"Internal engine error","line":null}}"#.to_string()
    })
}

/// Pure-Rust entry point behind [`run_project`].
pub fn run_project_json(files_json: &str, input_json: &str) -> String {
    let result = match (
        serde_json::from_str::<Project>(files_json),
        serde_json::from_str::<RunInput>(input_json),
    ) {
        (Ok(project), Ok(input)) => {
            openwick_script::run_project_in_current_thread(&project, &input, &Limits::default())
        }
        (Err(_), _) => RunResult::failed(
            0,
            ScriptError::new(
                "Invalid project (expected a JSON object of file path to source)",
                None,
            ),
        ),
        (_, Err(_)) => RunResult::failed(
            0,
            ScriptError::new("Invalid run input (expected a RunInput JSON object)", None),
        ),
    };
    result_json(&result)
}

/// Pure-Rust entry point behind [`compile_project`].
pub fn compile_project_json(files_json: &str) -> String {
    match serde_json::from_str::<Project>(files_json) {
        Ok(p) => compile_result(openwick_script::compile_project_in_current_thread(&p)),
        Err(_) => compile_result(Err(ScriptError::new(
            "Invalid project (expected a JSON object of file path to source)",
            None,
        ))),
    }
}

fn compile_result(r: Result<(), ScriptError>) -> String {
    match r {
        Ok(()) => r#"{"ok":true}"#.to_string(),
        Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
    }
}

/// Pure-Rust entry point behind [`compile`].
pub fn compile_json(source: &str) -> String {
    compile_result(openwick_script::compile_in_current_thread(source))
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

/// Runs a multi-file project. `files_json` is `{"main.star": "...", ...}`; `input_json` is a `RunInput`.
#[wasm_bindgen(js_name = runProject)]
pub fn run_project(files_json: &str, input_json: &str) -> String {
    run_project_json(files_json, input_json)
}

/// Validates every file of a multi-file project without running it.
#[wasm_bindgen(js_name = compileProject)]
pub fn compile_project(files_json: &str) -> String {
    compile_project_json(files_json)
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

    #[test]
    fn projects_json_in_json_out() {
        let input = r#"{"bars":[{"t":0,"o":1,"h":2,"l":0.5,"c":1.5,"v":1}],"kind":"indicator"}"#;
        let files = r#"{"main.star":"load('lib/a.star', 'f')\nprint(f())","lib/a.star":"def f():\n    return 42"}"#;
        let r: RunResult = serde_json::from_str(&run_project_json(files, input)).unwrap();
        assert!(r.error.is_none(), "{:?}", r.error);
        assert_eq!(r.logs, vec!["42"]);
        assert_eq!(compile_project_json(files), r#"{"ok":true}"#);

        let bad = r#"{"main.star":"load('nope.star', 'f')","a.star":""}"#;
        let r: RunResult = serde_json::from_str(&run_project_json(bad, input)).unwrap();
        let e = r.error.unwrap();
        assert_eq!(e.file.as_deref(), Some("main.star"));
        assert!(e.message.contains("unknown module"));
        let c = compile_project_json(bad);
        assert!(
            c.contains(r#""ok":false"#) && c.contains(r#""file":"main.star""#),
            "{c}"
        );

        let r: RunResult = serde_json::from_str(&run_project_json("[1]", input)).unwrap();
        assert!(r.error.unwrap().message.contains("Invalid project"));
        let r: RunResult = serde_json::from_str(&run_project_json(files, "nope")).unwrap();
        assert!(r.error.unwrap().message.contains("Invalid run input"));
        assert!(compile_project_json("nope").contains("Invalid project"));
    }
}
