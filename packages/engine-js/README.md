# @openwick/engine

The Openwick script engine (Starlark strategies and indicators, sandboxed, with a long/flat backtester) compiled to
WebAssembly.

```js
import { loadEngine } from "@openwick/engine";
const engine = await loadEngine();
const result = engine.run("plot('SMA', sma(close, 10))", { bars, kind: "indicator" });
```

See the [language reference](../../docs/LANGUAGE.md). Build with `npm run build` (needs `wasm-pack`), test with
`npm test`. License: Apache-2.0.
