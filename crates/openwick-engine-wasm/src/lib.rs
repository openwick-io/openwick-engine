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
//! * `runReport(filesJson, inputJson, requestJson) -> resultJson`: the full backtest pipeline (simulator, metrics,
//!   optional sweep / out-of-sample / Monte Carlo) for a strategy project. `requestJson` is a
//!   `openwick_script::simulate::ReportRequest`; the result is `{"ok":true,"report":Report}` or
//!   `{"ok":false,"error":{message,line,file?}}`.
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

/// Pure-Rust entry point behind [`run_report`].
pub fn run_report_json(files_json: &str, input_json: &str, request_json: &str) -> String {
    let fail = |m: &str| {
        serde_json::json!({"ok": false, "error": {"message": m, "line": null}}).to_string()
    };
    let Ok(project) = serde_json::from_str::<Project>(files_json) else {
        return fail("Invalid project (expected a JSON object of file path to source)");
    };
    let Ok(mut input) = serde_json::from_str::<RunInput>(input_json) else {
        return fail("Invalid run input (expected a RunInput JSON object)");
    };
    let Ok(req) = serde_json::from_str::<openwick_script::simulate::ReportRequest>(request_json)
    else {
        return fail("Invalid report request (expected a ReportRequest JSON object)");
    };
    input.kind = openwick_script::Kind::Strategy;
    match openwick_script::simulate::run_report_in_current_thread(
        &project,
        &input,
        &req,
        &Limits::default(),
    ) {
        Ok(report) => serde_json::json!({"ok": true, "report": report}).to_string(),
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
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

#[wasm_bindgen(js_name = runReport)]
pub fn run_report(files_json: &str, input_json: &str, request_json: &str) -> String {
    run_report_json(files_json, input_json, request_json)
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
    fn report_json_in_json_out() {
        let bars: Vec<_> = (0..60)
            .map(|i| {
                let c = 100.0 + 10.0 * ((i as f64) / 5.0).sin();
                format!(
                    r#"{{"t":{},"o":{c},"h":{},"l":{},"c":{c},"v":1}}"#,
                    i * 3_600_000,
                    c + 1.0,
                    c - 1.0
                )
            })
            .collect();
        let input = format!(r#"{{"bars":[{}]}}"#, bars.join(","));
        let files = r#"{"main.star":"f = ema(close, 3)\ns = ema(close, 8)\nfor i in range(len(close)):\n    if crossover(f, s, i):\n        signal(i, 'buy')\n    if crossunder(f, s, i):\n        signal(i, 'close')"}"#;
        let req = r#"{"settings":{"initial_capital":1000,"sizing":{"mode":"all_in"},"allow_short":false,"leverage":1,"fees":{"maker_pct":0.1,"taker_pct":0.1},"slippage_pct":0.1}}"#;
        let v: serde_json::Value =
            serde_json::from_str(&run_report_json(files, &input, req)).unwrap();
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!(v["report"]["manifest"]["verified_scope"], "computation");
        assert_eq!(v["report"]["equity"]["t"].as_array().unwrap().len(), 60);
        let bad: serde_json::Value =
            serde_json::from_str(&run_report_json(files, &input, "{}")).unwrap();
        assert_eq!(bad["ok"], false);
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
