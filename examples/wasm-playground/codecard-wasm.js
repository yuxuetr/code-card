// Zero-dependency, CSP-safe ES module loader for `codecard_core.wasm`.
// Uses only standard `WebAssembly.instantiate` + `TextEncoder`/`TextDecoder`.

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8");

export async function loadCodeCardWasm(wasmInput) {
  let instance;
  if (wasmInput instanceof Uint8Array || wasmInput instanceof ArrayBuffer) {
    const res = await WebAssembly.instantiate(wasmInput, {});
    instance = res.instance;
  } else {
    const url = wasmInput || new URL("./pkg/codecard_core.wasm", import.meta.url);
    const resp = await fetch(url);
    if (!resp.ok) {
      throw new Error(`Failed to fetch WASM binary (${resp.status}): ${url}`);
    }
    if (typeof WebAssembly.instantiateStreaming === "function") {
      try {
        const res = await WebAssembly.instantiateStreaming(resp.clone(), {});
        instance = res.instance;
      } catch (_) {
        const buf = await resp.arrayBuffer();
        const res = await WebAssembly.instantiate(buf, {});
        instance = res.instance;
      }
    } else {
      const buf = await resp.arrayBuffer();
      const res = await WebAssembly.instantiate(buf, {});
      instance = res.instance;
    }
  }

  const exports = instance.exports;

  function writeBytes(bytes) {
    const ptr = exports.codecard_alloc(bytes.length);
    new Uint8Array(exports.memory.buffer, ptr, bytes.length).set(bytes);
    return { ptr, len: bytes.length };
  }

  function readAndFree(packedBigInt) {
    const ptr = Number((packedBigInt >> 32n) & 0xffffffffn);
    const len = Number(packedBigInt & 0xffffffffn);
    const slice = new Uint8Array(exports.memory.buffer, ptr, len);
    const text = decoder.decode(slice.slice());
    exports.codecard_dealloc(ptr, len);
    return text;
  }

  function callWithString(fn, text, ...extra) {
    const bytes = encoder.encode(text);
    const { ptr, len } = writeBytes(bytes);
    try {
      return readAndFree(fn(ptr, len, ...extra));
    } finally {
      exports.codecard_dealloc(ptr, len);
    }
  }

  return {
    engineInfo() {
      return JSON.parse(readAndFree(exports.codecard_engine_info()));
    },
    validateIr(source) {
      return JSON.parse(callWithString(exports.codecard_validate_ir, source));
    },
    fixIr(source) {
      return JSON.parse(callWithString(exports.codecard_fix_ir, source));
    },
    renderSvg(source, stepIndex = 0) {
      return JSON.parse(callWithString(exports.codecard_render_svg, source, stepIndex));
    },
    renderSequenceFrame(source, timeMs = 0) {
      return JSON.parse(
        callWithString(exports.codecard_render_sequence_frame, source, timeMs >>> 0),
      );
    },
    exportAnimatedSvg(source) {
      return JSON.parse(callWithString(exports.codecard_export_animated_svg, source));
    },
    exportHtmlPlayer(source, embed = false) {
      return JSON.parse(
        callWithString(exports.codecard_export_html_player, source, embed ? 1 : 0),
      );
    },
    compileTraceJsonl(traceJsonl, options = {}) {
      const traceBytes = encoder.encode(traceJsonl);
      const optsBytes = encoder.encode(
        typeof options === "string" ? options : JSON.stringify(options || {}),
      );
      const tBuf = writeBytes(traceBytes);
      const oBuf = writeBytes(optsBytes);
      try {
        return JSON.parse(
          readAndFree(
            exports.codecard_compile_trace_jsonl(tBuf.ptr, tBuf.len, oBuf.ptr, oBuf.len),
          ),
        );
      } finally {
        exports.codecard_dealloc(tBuf.ptr, tBuf.len);
        exports.codecard_dealloc(oBuf.ptr, oBuf.len);
      }
    },
    registerFont(fontBytes) {
      const bytes = fontBytes instanceof Uint8Array ? fontBytes : new Uint8Array(fontBytes);
      const { ptr, len } = writeBytes(bytes);
      try {
        return exports.codecard_register_font(ptr, len);
      } finally {
        exports.codecard_dealloc(ptr, len);
      }
    },
    clearFonts() {
      exports.codecard_clear_fonts();
    },
  };
}
