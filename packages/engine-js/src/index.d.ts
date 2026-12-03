/** An OHLCV bar. `t` is the bar open time in Unix milliseconds. */
export interface Bar {
  t: number;
  o: number;
  h: number;
  l: number;
  c: number;
  v: number;
}

/** `strategy` scripts get backtest `stats`; `indicator` scripts do not. */
export type Kind = "strategy" | "indicator";

/** Everything a run needs besides the source. */
export interface RunInput {
  bars: Bar[];
  symbol?: string;
  interval?: string;
  /** Values for `param(name, default)` calls in the script. */
  params?: Record<string, number | boolean | string>;
  kind?: Kind;
}

export type Side = "buy" | "sell" | "close";

export interface Signal {
  /** Open time of the bar the signal was emitted on, Unix ms. */
  bar_time: number;
  side: Side;
  /** `close[i]` of that bar. */
  price: number;
  stop_loss: number | null;
  take_profit: number | null;
  note: string;
}

export interface Plot {
  name: string;
  pane: "price" | "new";
  /** Hex colour: #rgb, #rrggbb or #rrggbbaa. */
  color: string;
  /** `[time_ms, value]`; `null` marks warm-up bars and gaps. */
  points: Array<[number, number | null]>;
}

export interface HLine {
  name: string;
  value: number;
  pane: "price" | "new";
  color: string;
}

/** Long/flat backtest statistics (strategies only). */
export interface Stats {
  trades: number;
  /** Percent of closed trades that made money; `null` without trades. */
  win_rate: number | null;
  net_return_pct: number;
  max_drawdown_pct: number;
}

export interface ScriptError {
  message: string;
  /** 1-based script line, when known. */
  line: number | null;
}

export interface RunResult {
  bars: number;
  duration_ms: number;
  logs: string[];
  signals: Signal[];
  plots: Plot[];
  hlines: HLine[];
  /** Present for successful strategy runs. */
  stats?: Stats;
  /** Present when the script failed to compile, hit a limit, or raised an error. */
  error?: ScriptError;
}

export type CompileResult = { ok: true } | { ok: false; error: ScriptError };

export type WasmSource = string | URL | Request | Response | ArrayBuffer | Uint8Array | WebAssembly.Module;

export interface Engine {
  /** Engine version. */
  version(): string;
  /** Validate a script without running it. */
  compile(source: string): CompileResult;
  /** Run a script over `input.bars`. Never throws for script problems: see `RunResult.error`. */
  run(source: string, input: RunInput): RunResult;
  /** Like `run` but with raw JSON on both sides (no (de)serialisation in the wrapper). */
  runJson(source: string, inputJson: string): string;
}

/** Loads the WebAssembly module (once) and returns the engine. */
export function loadEngine(source?: WasmSource): Promise<Engine>;
