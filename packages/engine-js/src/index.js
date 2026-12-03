// @openwick/engine: thin wrapper around the wasm-bindgen output (JSON in, JSON out).
import init, {
  initSync,
  run as wasmRun,
  compile as wasmCompile,
  runProject as wasmRunProject,
  compileProject as wasmCompileProject,
  version as wasmVersion,
} from "../wasm/openwick_engine.js";

let ready = null;

/**
 * Loads the WebAssembly module once and returns the engine.
 *
 * In browsers/bundlers the `.wasm` file is fetched relative to the module. In Node it is read from disk. You can
 * also pass your own source: a URL, `Response`, `ArrayBuffer`/`Uint8Array` or a compiled `WebAssembly.Module`.
 *
 * @param {import("./index.d.ts").WasmSource} [source]
 * @returns {Promise<import("./index.d.ts").Engine>}
 */
export function loadEngine(source) {
  if (!ready) {
    ready = (async () => {
      if (source !== undefined) {
        await init({ module_or_path: source });
      } else if (typeof process !== "undefined" && process.versions && process.versions.node) {
        const { readFile } = await import("node:fs/promises");
        const { fileURLToPath } = await import("node:url");
        const bytes = await readFile(fileURLToPath(new URL("../wasm/openwick_engine_bg.wasm", import.meta.url)));
        initSync({ module: bytes });
      } else {
        await init();
      }
      return makeEngine();
    })();
  }
  return ready;
}

function makeEngine() {
  return {
    version: () => wasmVersion(),
    compile(source) {
      return JSON.parse(wasmCompile(source));
    },
    run(source, input) {
      return JSON.parse(wasmRun(source, JSON.stringify(input)));
    },
    runJson(source, inputJson) {
      return wasmRun(source, inputJson);
    },
    compileProject(files) {
      return JSON.parse(wasmCompileProject(JSON.stringify(files)));
    },
    runProject(files, input) {
      return JSON.parse(wasmRunProject(JSON.stringify(files), JSON.stringify(input)));
    },
    runProjectJson(filesJson, inputJson) {
      return wasmRunProject(filesJson, inputJson);
    },
  };
}
