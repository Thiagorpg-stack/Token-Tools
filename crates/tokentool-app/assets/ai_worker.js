/* TokenTool Dedicated AI Web Worker (ONNX Runtime Web + IndexedDB + SHA-384/SHA-256 verification) */
"use strict";

var DB_NAME = "tokentool_ai_models_v1";
var STORE = "models";
var ACTIVE_KEY = "active_model";

var ORT_LOCAL_SCRIPT = "./models/ort/ort.wasm.min.js";
var ORT_LOCAL_WASM_BASE = "./models/ort/";
var ORT_CDN_SCRIPT = "https://cdn.jsdelivr.net/npm/onnxruntime-web@1.20.1/dist/ort.wasm.min.js";
var ORT_CDN_WASM_BASE = "https://cdn.jsdelivr.net/npm/onnxruntime-web@1.20.1/dist/";
var ORT_SCRIPT_SHA384_B64 = "6hgW9I+eQKl5CrHLstudPd4L3E2eTYHm+qNKvf4pI+RZnfBJILOHAiaalHV+trgG";

var MODEL_U2NETP_SHA256 = "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8";
var MODEL_RMBG14_SHA256 = "a6648479275dfd0ede0f3a8abc20aa5c437b394681b05e5af6d268250aaf40f3";
var MODEL_RMBG14_PINNED_URL =
    "https://huggingface.co/briaai/RMBG-1.4/resolve/da1d078376e6691105a5530a374a010627fc60b5/onnx/model_quantized.onnx";

var MAX_U2NETP_BYTES = 16 * 1024 * 1024;
var MAX_RMBG14_BYTES = 64 * 1024 * 1024;
var MAX_CUSTOM_MODEL_BYTES = 128 * 1024 * 1024;

var cachedSession = null;
var cachedModelName = null;
var ortLoaded = false;

function bufToHex(buffer) {
    var bytes = new Uint8Array(buffer);
    var hex = "";
    for (var i = 0; i < bytes.length; i++) {
        hex += bytes[i].toString(16).padStart(2, "0");
    }
    return hex;
}

function bufToBase64(buffer) {
    var bytes = new Uint8Array(buffer);
    var bin = "";
    for (var i = 0; i < bytes.length; i++) {
        bin += String.fromCharCode(bytes[i]);
    }
    return btoa(bin);
}

async function verifySha384Base64(uint8, expectedB64, label) {
    var digest = await crypto.subtle.digest("SHA-384", uint8);
    var actual = bufToBase64(digest);
    if (actual !== expectedB64) {
        throw new Error(label + " SHA-384 integrity mismatch");
    }
}

async function verifySha256Hex(uint8, expectedHex, label) {
    var digest = await crypto.subtle.digest("SHA-256", uint8);
    var actual = bufToHex(digest);
    if (actual !== expectedHex.toLowerCase()) {
        throw new Error(label + " SHA-256 mismatch (expected " + expectedHex + ", got " + actual + ")");
    }
}

function openDb() {
    return new Promise(function (resolve, reject) {
        var req = indexedDB.open(DB_NAME, 1);
        req.onupgradeneeded = function (e) {
            var db = e.target.result;
            if (!db.objectStoreNames.contains(STORE)) {
                db.createObjectStore(STORE);
            }
        };
        req.onsuccess = function () { resolve(req.result); };
        req.onerror = function () { reject(new Error("IndexedDB unavailable")); };
        req.onblocked = function () { reject(new Error("IndexedDB blocked by another tab")); };
    });
}

async function getStoredModel() {
    var db = await openDb();
    return new Promise(function (resolve, reject) {
        var tx = db.transaction(STORE, "readonly");
        var req = tx.objectStore(STORE).get(ACTIVE_KEY);
        req.onsuccess = function () { db.close(); resolve(req.result || null); };
        req.onerror = function () { db.close(); reject(new Error("Failed reading cached model")); };
    });
}

async function releaseCachedSession() {
    if (cachedSession && typeof cachedSession.release === "function") {
        try {
            await cachedSession.release();
        } catch (_) {}
    }
    cachedSession = null;
    cachedModelName = null;
}

async function putStoredModel(name, bytes) {
    var db = await openDb();
    await new Promise(function (resolve, reject) {
        var tx = db.transaction(STORE, "readwrite");
        var settled = false;
        tx.oncomplete = function () { if (!settled) { settled = true; db.close(); resolve(); } };
        tx.onerror = function () { if (!settled) { settled = true; db.close(); reject(new Error("Failed caching model")); } };
        tx.onabort = function () { if (!settled) { settled = true; db.close(); reject(new Error("Model cache transaction aborted")); } };
        tx.objectStore(STORE).put({ name: name, bytes: bytes }, ACTIVE_KEY);
    });
    await releaseCachedSession();
    return name;
}

async function readStreamBounded(resp, maxBytes, label) {
    var cl = resp.headers.get("content-length");
    if (cl) {
        var parsed = Number(cl);
        if (Number.isFinite(parsed) && parsed > maxBytes) {
            throw new Error(label + " exceeds max size (" + maxBytes + " bytes)");
        }
    }
    if (resp.body && typeof resp.body.getReader === "function") {
        var reader = resp.body.getReader();
        var chunks = [];
        var total = 0;
        while (true) {
            var res = await reader.read();
            if (res.done) break;
            var val = res.value;
            total += val.byteLength;
            if (total > maxBytes) {
                try { await reader.cancel(); } catch (_) {}
                throw new Error(label + " exceeded safety byte cap (" + maxBytes + ")");
            }
            chunks.push(val);
        }
        var merged = new Uint8Array(total);
        var off = 0;
        for (var i = 0; i < chunks.length; i++) {
            merged.set(chunks[i], off);
            off += chunks[i].byteLength;
        }
        return merged;
    }
    var ab = await resp.arrayBuffer();
    if (ab.byteLength > maxBytes) {
        throw new Error(label + " exceeded safety byte cap (" + maxBytes + ")");
    }
    return new Uint8Array(ab);
}

async function fetchAndVerifyOrt(url, wasmBase) {
    var isLocal = url.indexOf("./") === 0;
    var opts = isLocal
        ? { cache: "no-cache" }
        : { mode: "cors", credentials: "omit", referrerPolicy: "no-referrer" };
    var resp = await fetch(url, opts);
    if (!resp.ok) {
        throw new Error("HTTP " + resp.status + " fetching " + url);
    }
    var u8 = await readStreamBounded(resp, 4 * 1024 * 1024, "ort.wasm.min.js");
    await verifySha384Base64(u8, ORT_SCRIPT_SHA384_B64, "ort.wasm.min.js");
    var blob = new Blob([u8], { type: "application/javascript" });
    var blobUrl = URL.createObjectURL(blob);
    try {
        importScripts(blobUrl);
    } finally {
        URL.revokeObjectURL(blobUrl);
    }
    if (!self.ort) {
        throw new Error("onnxruntime-web loaded but self.ort missing");
    }
    self.ort.env.wasm.wasmPaths = new URL(wasmBase, self.location.href).href;
    self.ort.env.wasm.numThreads = 1;
    ortLoaded = true;
}

async function ensureOrtLoaded() {
    if (ortLoaded && self.ort) {
        return self.ort;
    }
    var lastErr = null;
    try {
        await fetchAndVerifyOrt(ORT_LOCAL_SCRIPT, ORT_LOCAL_WASM_BASE);
        return self.ort;
    } catch (e) {
        lastErr = e;
    }
    try {
        await fetchAndVerifyOrt(ORT_CDN_SCRIPT, ORT_CDN_WASM_BASE);
        return self.ort;
    } catch (e) {
        throw new Error("Could not load verified onnxruntime-web: " + (e || lastErr));
    }
}

async function fetchLocalChunked(baseUrl, partCount, maxTotalBytes) {
    var bufs = [];
    var total = 0;
    for (var p = 0; p < partCount; p++) {
        var resp = await fetch(baseUrl + ".part" + p, { cache: "no-cache" });
        if (!resp.ok) {
            throw new Error("HTTP " + resp.status + " on part " + p);
        }
        var u8 = await readStreamBounded(resp, maxTotalBytes - total, "model part " + p);
        bufs.push(u8);
        total += u8.byteLength;
    }
    var merged = new Uint8Array(total);
    var off = 0;
    for (var k = 0; k < bufs.length; k++) {
        merged.set(bufs[k], off);
        off += bufs[k].byteLength;
    }
    return merged;
}

function resizeRgbaFallback(src, sw, sh, dw, dh) {
    var dst = new Uint8ClampedArray(dw * dh * 4);
    var xRatio = sw / dw;
    var yRatio = sh / dh;
    for (var y = 0; y < dh; y++) {
        var sy = (y + 0.5) * yRatio - 0.5;
        var y0 = Math.max(0, Math.min(sh - 1, Math.floor(sy)));
        var y1 = Math.min(sh - 1, y0 + 1);
        var fy = Math.max(0, sy - y0);
        for (var x = 0; x < dw; x++) {
            var sx = (x + 0.5) * xRatio - 0.5;
            var x0 = Math.max(0, Math.min(sw - 1, Math.floor(sx)));
            var x1 = Math.min(sw - 1, x0 + 1);
            var fx = Math.max(0, sx - x0);
            var w00 = (1 - fx) * (1 - fy);
            var w10 = fx * (1 - fy);
            var w01 = (1 - fx) * fy;
            var w11 = fx * fy;
            var i00 = (y0 * sw + x0) * 4;
            var i10 = (y0 * sw + x1) * 4;
            var i01 = (y1 * sw + x0) * 4;
            var i11 = (y1 * sw + x1) * 4;
            var di = (y * dw + x) * 4;
            for (var c = 0; c < 4; c++) {
                dst[di + c] = Math.round(
                    src[i00 + c] * w00 +
                    src[i10 + c] * w10 +
                    src[i01 + c] * w01 +
                    src[i11 + c] * w11
                );
            }
        }
    }
    return dst;
}

function resizeRgba(rgbaBytes, width, height, targetW, targetH) {
    var clamped = new Uint8ClampedArray(rgbaBytes.buffer, rgbaBytes.byteOffset, rgbaBytes.byteLength);
    if (typeof OffscreenCanvas !== "undefined") {
        try {
            var srcCanvas = new OffscreenCanvas(width, height);
            var srcCtx = srcCanvas.getContext("2d");
            srcCtx.putImageData(new ImageData(clamped, width, height), 0, 0);
            var dstCanvas = new OffscreenCanvas(targetW, targetH);
            var dstCtx = dstCanvas.getContext("2d");
            dstCtx.drawImage(srcCanvas, 0, 0, targetW, targetH);
            return dstCtx.getImageData(0, 0, targetW, targetH).data;
        } catch (_) {}
    }
    return resizeRgbaFallback(clamped, width, height, targetW, targetH);
}

async function handleHasCachedModel() {
    try {
        var rec = await getStoredModel();
        return rec && rec.name ? String(rec.name) : "";
    } catch (_) {
        return "";
    }
}

async function handleSaveModelBytes(name, bytes) {
    if (!bytes || bytes.byteLength < 1024 || bytes.byteLength > MAX_CUSTOM_MODEL_BYTES) {
        throw new Error("Invalid ONNX model file size");
    }
    var safeName = String(name || "custom.onnx");
    var lower = safeName.toLowerCase();
    if (lower === "u2netp.onnx") {
        await verifySha256Hex(bytes, MODEL_U2NETP_SHA256, safeName);
    } else if (lower === "rmbg-1.4.onnx" || lower === "rmbg-1.4-quant.onnx") {
        await verifySha256Hex(bytes, MODEL_RMBG14_SHA256, safeName);
    }
    var copy = new Uint8Array(bytes);
    await putStoredModel(safeName, copy);
    return safeName;
}

async function handleDownloadModel(kind) {
    var candidates;
    var fileName;
    var expectedSha;
    var maxBytes;
    if (kind === "rmbg14") {
        fileName = "rmbg-1.4-quant.onnx";
        expectedSha = MODEL_RMBG14_SHA256;
        maxBytes = MAX_RMBG14_BYTES;
        try {
            var merged = await fetchLocalChunked("./models/rmbg-1.4-quant.onnx", 3, maxBytes);
            await verifySha256Hex(merged, expectedSha, fileName);
            await putStoredModel(fileName, merged);
            return { name: fileName, size: merged.byteLength };
        } catch (_) {}
        candidates = [
            "./models/rmbg-1.4-quant.onnx",
            MODEL_RMBG14_PINNED_URL
        ];
    } else {
        fileName = "u2netp.onnx";
        expectedSha = MODEL_U2NETP_SHA256;
        maxBytes = MAX_U2NETP_BYTES;
        candidates = [
            "./models/u2netp.onnx",
            "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx"
        ];
    }

    var lastErr = "Download failed";
    for (var i = 0; i < candidates.length; i++) {
        try {
            var isLocal = candidates[i].indexOf("./") === 0;
            var opts = isLocal
                ? { cache: "no-cache" }
                : { mode: "cors", credentials: "omit", referrerPolicy: "no-referrer" };
            var resp = await fetch(candidates[i], opts);
            if (!resp.ok) {
                lastErr = "HTTP " + resp.status;
                continue;
            }
            var u8 = await readStreamBounded(resp, maxBytes, fileName);
            if (u8.byteLength < 100000) {
                lastErr = "Downloaded file too small";
                continue;
            }
            await verifySha256Hex(u8, expectedSha, fileName);
            await putStoredModel(fileName, u8);
            return { name: fileName, size: u8.byteLength };
        } catch (err) {
            lastErr = String(err);
        }
    }
    throw new Error(lastErr + " (use Load .onnx... to load from disk)");
}

async function handleRunInference(rgbaBytes, width, height) {
    var rec = await getStoredModel();
    if (!rec || !rec.bytes) {
        throw new Error("No neural ONNX model cached");
    }
    var ort = await ensureOrtLoaded();
    if (!cachedSession || cachedModelName !== rec.name) {
        await releaseCachedSession();
        try {
            cachedSession = await ort.InferenceSession.create(rec.bytes, {
                executionProviders: ["webgpu", "wasm"]
            });
        } catch (_) {
            cachedSession = await ort.InferenceSession.create(rec.bytes, {
                executionProviders: ["wasm"]
            });
        }
        cachedModelName = rec.name;
    }

    var lower = String(rec.name || "").toLowerCase();
    var isRmbg = lower.indexOf("rmbg") >= 0 || lower.indexOf("isnet") >= 0;
    var target = isRmbg ? 1024 : 320;
    var pix = resizeRgba(rgbaBytes, width, height, target, target);

    var plane = target * target;
    var inputData = new Float32Array(3 * plane);
    if (isRmbg) {
        for (var i = 0; i < plane; i++) {
            inputData[i] = pix[i * 4] / 255.0 - 0.5;
            inputData[plane + i] = pix[i * 4 + 1] / 255.0 - 0.5;
            inputData[2 * plane + i] = pix[i * 4 + 2] / 255.0 - 0.5;
        }
    } else {
        for (var j = 0; j < plane; j++) {
            inputData[j] = (pix[j * 4] / 255.0 - 0.485) / 0.229;
            inputData[plane + j] = (pix[j * 4 + 1] / 255.0 - 0.456) / 0.224;
            inputData[2 * plane + j] = (pix[j * 4 + 2] / 255.0 - 0.406) / 0.225;
        }
    }

    var inputName = cachedSession.inputNames[0];
    var inputTensor = null;
    var outTensor = null;
    try {
        inputTensor = new ort.Tensor("float32", inputData, [1, 3, target, target]);
        var feeds = {};
        feeds[inputName] = inputTensor;
        var results = await cachedSession.run(feeds);
        outTensor = results[cachedSession.outputNames[0]];
        var raw = outTensor.data;
        var outDims = outTensor.dims || [1, 1, target, target];
        var oh = outDims[outDims.length - 2] || target;
        var ow = outDims[outDims.length - 1] || target;
        var count = ow * oh;
        if (!raw || raw.length < count || ow <= 0 || oh <= 0 || ow > 4096 || oh > 4096) {
            throw new Error("Invalid ONNX output tensor shape");
        }

        var mn = Infinity;
        var mx = -Infinity;
        for (var k = 0; k < count; k++) {
            var v = raw[k];
            if (!Number.isFinite(v)) continue;
            if (v < mn) mn = v;
            if (v > mx) mx = v;
        }
        var span = mx - mn;
        var mask = new Uint8Array(count);
        if (Number.isFinite(span) && span > 1e-6) {
            for (var m = 0; m < count; m++) {
                var val = raw[m];
                var norm = Number.isFinite(val) ? (val - mn) / span : 0;
                mask[m] = Math.max(0, Math.min(255, Math.round(norm * 255)));
            }
        }
        return { width: ow, height: oh, mask: mask, modelName: cachedModelName };
    } finally {
        if (inputTensor && typeof inputTensor.dispose === "function") {
            try { inputTensor.dispose(); } catch (_) {}
        }
        if (outTensor && typeof outTensor.dispose === "function") {
            try { outTensor.dispose(); } catch (_) {}
        }
    }
}

self.onmessage = async function (ev) {
    var msg = ev.data || {};
    var id = msg.id;
    try {
        var result;
        var transfer = [];
        if (msg.op === "hasCachedModel") {
            result = await handleHasCachedModel();
        } else if (msg.op === "saveModelBytes") {
            result = await handleSaveModelBytes(msg.name, msg.bytes);
        } else if (msg.op === "downloadModel") {
            result = await handleDownloadModel(msg.kind);
        } else if (msg.op === "runInference") {
            result = await handleRunInference(msg.rgbaBytes, msg.width, msg.height);
            if (result && result.mask && result.mask.buffer) {
                transfer.push(result.mask.buffer);
            }
        } else {
            throw new Error("Unknown AI worker operation: " + String(msg.op));
        }
        self.postMessage({ id: id, ok: true, result: result }, transfer);
    } catch (err) {
        self.postMessage({ id: id, ok: false, error: err && err.message ? err.message : String(err) });
    }
};
