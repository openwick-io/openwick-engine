# @openwick/engine

The Openwick script engine (Starlark strategies and indicators, sandboxed, with a long/flat backtester) compiled to
WebAssembly.

```js
import { loadEngine } from "@openwick/engine";
const engine = await loadEngine();
const result = engine.run("plot('SMA', sma(close, 10))", { bars, kind: "indicator" });

// several files (entry: main.star); errors carry `error.file`
const r = engine.runProject({ "main.star": "load('lib/a.star', 'f')\nplot('f', f(close))", "lib/a.star": "def f(s):\n    return sma(s, 5)" }, { bars, kind: "indicator" });
```

See the [language reference](../../docs/LANGUAGE.md). Build with `npm run build` (needs `wasm-pack`), test with
`npm test`. License: AGPL-3.0-only.
