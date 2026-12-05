//! # openwick-script
//!
//! The Openwick script language: a sandboxed [Starlark](https://github.com/bazelbuild/starlark) dialect for
//! trading strategies and indicators, plus the technical-analysis builtins and per-run resource limits.
//!
//! * No I/O of any kind: no files, no network, no clock, no randomness. `load()` only reaches other files of
//!   the same in-memory [`Project`].
//! * Inputs are plain lists (`open high low close volume time`) plus `symbol` and `interval`.
//! * [`run`] never panics and never returns host details: every failure lands in [`RunResult::error`].
//!
//! ```
//! use openwick_script::{run, test_utils, Kind, RunInput};
//! let input = RunInput {
//!     bars: test_utils::synthetic_bars(100).into(),
//!     symbol: "TEST".into(),
//!     interval: "1h".into(),
//!     params: serde_json::json!({}),
//!     kind: Kind::Indicator,
//! };
//! let r = run("plot('SMA', sma(close, 10))", &input);
//! assert!(r.error.is_none());
//! assert_eq!(r.plots[0].points.len(), 100);
//! ```
mod builtins;
pub mod guard;
pub mod limits;
mod project;
mod runtime;
pub mod simulate;
pub mod ta;
pub mod test_utils;

use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use limits::Limits;
pub use openwick_backtest::Stats;
pub use project::{check_path, Project};
pub use runtime::{
    compile, compile_in_current_thread, compile_project, compile_project_in_current_thread, run,
    run_in_current_thread, run_project, run_project_in_current_thread, run_project_with_limits,
    run_with_limits, INTERPRETER_STACK_BYTES,
};

/// An OHLCV bar. `t` = open time, Unix ms.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bar {
    pub t: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
    pub v: f64,
}

/// `strategy` scripts get backtest `stats`; `indicator` scripts do not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Strategy,
    #[default]
    Indicator,
}

impl Kind {
    /// `"strategy"` -> `Strategy`, anything else -> `Indicator`.
    pub fn parse(s: &str) -> Self {
        if s == "strategy" {
            Kind::Strategy
        } else {
            Kind::Indicator
        }
    }
}

/// Everything a run needs besides the source. JSON-serialisable (this is what crosses the process and wasm
/// boundaries).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunInput {
    pub bars: Arc<Vec<Bar>>,
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub interval: String,
    /// Values for `param(name, default)`: a JSON object (anything else is treated as empty).
    #[serde(default)]
    pub params: serde_json::Value,
    #[serde(default)]
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptError {
    pub message: String,
    pub line: Option<usize>,
    /// Project file the error belongs to. Only set for projects of more than one file (so single-source output
    /// is unchanged); then always set when the error can be attributed to a file.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub file: Option<String>,
}

impl ScriptError {
    pub fn new(message: impl Into<String>, line: Option<usize>) -> Self {
        Self {
            message: message.into(),
            line,
            file: None,
        }
    }

    /// One-line form, e.g. for storing next to a script version.
    pub fn display(&self) -> String {
        match (&self.file, self.line) {
            (Some(f), Some(l)) => format!("{} ({f}, line {l})", self.message),
            (Some(f), None) => format!("{} ({f})", self.message),
            (None, Some(l)) => format!("{} (line {l})", self.message),
            (None, None) => self.message.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalOut {
    pub bar_time: i64,
    pub side: String,
    pub price: f64,
    pub stop_loss: Option<f64>,
    pub take_profit: Option<f64>,
    pub note: String,
    /// Bar index inside the run window (not serialised).
    #[serde(skip)]
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plot {
    pub name: String,
    pub pane: String,
    pub color: String,
    pub points: Vec<(i64, Option<f64>)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HLine {
    pub name: String,
    pub value: f64,
    pub pane: String,
    pub color: String,
}

/// The result of one run. The JSON shape is a stable public contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunResult {
    pub bars: usize,
    pub duration_ms: u64,
    pub logs: Vec<String>,
    pub signals: Vec<SignalOut>,
    pub plots: Vec<Plot>,
    pub hlines: Vec<HLine>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub stats: Option<Stats>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub error: Option<ScriptError>,
}

impl RunResult {
    pub fn failed(bars: usize, error: ScriptError) -> Self {
        Self {
            bars,
            duration_ms: 0,
            logs: vec![],
            signals: vec![],
            plots: vec![],
            hlines: vec![],
            stats: None,
            error: Some(error),
        }
    }
}
