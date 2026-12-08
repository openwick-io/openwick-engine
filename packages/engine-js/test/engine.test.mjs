import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { loadEngine } from "../src/index.js";

function bars(n) {
  const out = [];
  let prev = 100;
  for (let i = 0; i < n; i++) {
    const c = 100 + 12 * Math.sin(i / 25) + 4 * Math.sin(i / 6) + 0.03 * i;
    const o = i === 0 ? c : prev;
    prev = c;
    out.push({
      t: 1704067200000 + i * 3600000,
      o,
      h: Math.max(o, c) + 0.2,
      l: Math.min(o, c) - 0.2,
      c,
      v: 1000 + 800 * Math.sin(i / 7) ** 2 + (i % 17 === 0 ? 3000 : 0),
    });
  }
  return out;
}

const exampleUrl = (name) => new URL(`../../../examples/${name}.star`, import.meta.url);

test("loads and reports a version", async () => {
  const engine = await loadEngine();
  assert.match(engine.version(), /^\d+\.\d+\.\d+/);
});

test("runs an example strategy and returns stats", async () => {
  const engine = await loadEngine();
  const source = await readFile(exampleUrl("ema_cross"), "utf8");
  const r = engine.run(source, { bars: bars(500), symbol: "BTCUSDT", interval: "1h", kind: "strategy" });
  assert.equal(r.error, undefined);
  assert.equal(r.bars, 500);
  assert.ok(r.signals.length > 0);
  assert.equal(r.plots.length, 2);
  assert.equal(r.plots[0].points.length, 500);
  assert.equal(typeof r.stats.net_return_pct, "number");
  assert.ok(r.signals.every((s) => ["buy", "sell", "close"].includes(s.side)));
});

test("runs an example indicator", async () => {
  const engine = await loadEngine();
  const source = await readFile(exampleUrl("rsi_pro"), "utf8");
  const r = engine.run(source, { bars: bars(300), kind: "indicator" });
  assert.equal(r.error, undefined);
  assert.equal(r.signals.length, 0);
  assert.equal(r.stats, undefined);
  assert.equal(r.hlines.length, 3);
});

test("every example runs in wasm", async () => {
  const engine = await loadEngine();
  const { readdir } = await import("node:fs/promises");
  const dir = new URL("../../../examples/", import.meta.url);
  const files = (await readdir(dir)).filter((f) => f.endsWith(".star"));
  assert.equal(files.length, 24);
  for (const f of files) {
    const source = await readFile(new URL(f, dir), "utf8");
    const kind = source.startsWith("# kind: strategy") ? "strategy" : "indicator";
    const r = engine.run(source, { bars: bars(500), kind });
    assert.equal(r.error, undefined, `${f}: ${JSON.stringify(r.error)}`);
    assert.ok(kind === "strategy" ? r.signals.length > 0 : r.plots.length > 0, f);
  }
});

test("matches the native engine's numbers", async () => {
  const engine = await loadEngine();
  const r = engine.run("plot('x', sma(close, 3))\nprint(len(close))", {
    bars: [1, 2, 3, 4, 5].map((c, i) => ({ t: i, o: c, h: c, l: c, c, v: 1 })),
  });
  assert.deepEqual(r.plots[0].points, [[0, null], [1, null], [2, 2], [3, 3], [4, 4]]);
  assert.deepEqual(r.logs, ["5"]);
});

test("script errors come back as data with a line number", async () => {
  const engine = await loadEngine();
  const r = engine.run("x = 1\nfail('boom')", { bars: bars(10) });
  assert.equal(r.error.message, "fail: boom");
  assert.equal(r.error.line, 2);
  assert.deepEqual(r.plots, []);
});

test("sandbox rules hold in wasm: no load, no while, step budget", async () => {
  const engine = await loadEngine();
  assert.match(engine.run("load('x.star', 'y')", { bars: bars(5) }).error.message, /load/);
  assert.match(engine.run("while True:\n    pass", { bars: bars(5) }).error.message, /while/);
  const r = engine.run("for i in range(1000000):\n    for j in range(1000000):\n        pass", { bars: bars(5) });
  assert.match(r.error.message, /step limit|time limit/);
  const deep = "x = " + "(".repeat(2000) + "1" + ")".repeat(2000);
  assert.match(engine.run(deep, { bars: bars(5) }).error.message, /too deeply nested/);
});

test("compile validates", async () => {
  const engine = await loadEngine();
  assert.deepEqual(engine.compile("x = sma(close, 5)"), { ok: true });
  const bad = engine.compile("x = (");
  assert.equal(bad.ok, false);
  assert.ok(bad.error.line >= 1);
});

test("bad input is reported, not thrown", async () => {
  const engine = await loadEngine();
  const r = JSON.parse(engine.runJson("x = 1", "not json"));
  assert.match(r.error.message, /Invalid run input/);
});

test("params are honoured", async () => {
  const engine = await loadEngine();
  const source = await readFile(exampleUrl("ema_cross"), "utf8");
  const a = engine.run(source, { bars: bars(500), kind: "strategy", params: { fast: 5, slow: 40 } });
  const b = engine.run(source, { bars: bars(500), kind: "strategy" });
  assert.notDeepEqual(a.signals, b.signals);
});

const projectUrl = (rel) => new URL(`../../../examples/projects/trend-filter/${rel}`, import.meta.url);

test("runs the example multi-file project", async () => {
  const engine = await loadEngine();
  const files = {};
  for (const rel of ["main.star", "lib/signals.star", "lib/filters.star"]) {
    files[rel] = await readFile(projectUrl(rel), "utf8");
  }
  assert.deepEqual(engine.compileProject(files), { ok: true });
  const r = engine.runProject(files, { bars: bars(1000), symbol: "BTCUSDT", interval: "1h", kind: "strategy" });
  assert.equal(r.error, undefined, JSON.stringify(r.error));
  assert.equal(r.plots.length, 2);
  assert.ok(r.signals.length > 0);
  assert.deepEqual(r.logs, ["bars: 1000"]);
  assert.equal(typeof r.stats.net_return_pct, "number");
  // a one-file project is exactly the single-source API
  const src = "plot('x', sma(close, 3))";
  const a = engine.run(src, { bars: bars(50) });
  const b = engine.runProject({ "main.star": src }, { bars: bars(50) });
  a.duration_ms = b.duration_ms = 0;
  assert.deepEqual(a, b);
});

test("project errors carry the failing file and line", async () => {
  const engine = await loadEngine();
  const files = {
    "main.star": "load('lib/a.star', 'f')\nf()",
    "lib/a.star": "def f():\n    x = 1\n    fail('deep')\n",
  };
  const r = engine.runProject(files, { bars: bars(10) });
  assert.equal(r.error.file, "lib/a.star");
  assert.equal(r.error.line, 3);
  assert.match(r.error.message, /deep/);
  assert.equal(engine.run("fail('x')", { bars: bars(5) }).error.file, undefined);
});

test("project sandbox rules hold in wasm: confined load, cycles, limits", async () => {
  const engine = await loadEngine();
  const run = (files) => engine.runProject(files, { bars: bars(5) });
  for (const p of ["../x.star", "/etc/passwd", "LIB/a.star", "lib\\a.star", "lib/a.star "]) {
    const e = run({ "main.star": `load(${JSON.stringify(p)}, 'x')`, "lib/a.star": "x = 1" }).error;
    assert.match(e.message, /unknown module/, p);
    assert.equal(e.file, "main.star");
  }
  assert.equal(
    run({ "main.star": "load('a.star', 'x')", "a.star": "load('main.star', 'x')\nx = 1" }).error.message,
    "Cyclic load: main.star -> a.star -> main.star",
  );
  const many = { "main.star": "x = 1" };
  for (let i = 0; i < 50; i++) many[`f${i}.star`] = "x = 1";
  assert.match(run(many).error.message, /Too many files/);
  assert.match(run({ "main.star": "x = 1", "../evil.star": "" }).error.message, /Invalid file path/);
  assert.match(run({ "lib/a.star": "x = 1" }).error.message, /main\.star/);
  const c = engine.compileProject({ "main.star": "x = 1", "lib/bad.star": "y = (" });
  assert.equal(c.ok, false);
  assert.equal(c.error.file, "lib/bad.star");
  // a module whose top level builds an absurdly deep value must not blow the (wasm) stack
  const deep = engine.runProject(
    { "main.star": "load('a.star', 'x')", "a.star": "x = []\nfor i in range(1000000):\n    x = (x,)\n" },
    { bars: bars(5) },
  );
  assert.match(deep.error.message, /top level/);
  const bad = JSON.parse(engine.runProjectJson("[1]", "{}"));
  assert.match(bad.error.message, /Invalid project/);
});
