/* global window, document, navigator, Crypto, performance, location, screen, console, URL, KeyboardEvent, __CFG__ */
(() => {
  if (window.crypto && typeof window.crypto.randomUUID !== "function") {
    const fallbackUuid = "00000000-0000-4000-8000-000000000000";
    const uuid = () => fallbackUuid;
    try {
      Object.defineProperty(Crypto.prototype, "randomUUID", { value: uuid, configurable: true });
    } catch {
      try {
        window.crypto.randomUUID = uuid;
      } catch {
        // ignore read-only fallback
      }
    }
  }
  const CFG = __CFG__;
  const P3 = (window.__phase3 = {
    cfg: CFG,
    startedAt: performance.now(),
    fetches: [],
    decodes: [],
    transfers: [],
    workers: [],
    maxTex: [],
    jsErrors: [],
    consoleErrors: [],
    activity: 0,
  });
  const now = () => performance.now();
  const errStr = (e) => (e instanceof Error ? `${e.name}: ${e.message}` : String(e));
  const bump = () => {
    P3.activity += 1;
  };
  window.addEventListener("error", (e) => {
    P3.jsErrors.push(String(e.message || e.error || "error"));
    bump();
  });
  window.addEventListener("unhandledrejection", (e) => {
    P3.jsErrors.push("rejection: " + errStr(e.reason));
    bump();
  });
  const origConsoleError = console.error.bind(console);
  console.error = (...args) => {
    P3.consoleErrors.push(args.map(String).join(" "));
    bump();
    return origConsoleError(...args);
  };

  let callbackId = 1;
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => undefined };
  window.__TAURI_INTERNALS__ = {
    transformCallback: (cb) => {
      const id = callbackId++;
      window[`_${id}`] = cb;
      return id;
    },
    convertFileSrc: (p) => `/fixtures/${String(p).replace(/^\/+/, "")}`,
    invoke: async (cmd) => {
      if (cmd === "last_book") {
        return {
          id: "phase3",
          title: "Phase 3 fixture",
          root: "/phase3",
          lastReadPage: CFG.lastReadPage ?? 0,
          saveSeq: 0,
          pages: CFG.pages.map((p) => ({
            path: `${CFG.bookDir}/${p.file}`,
            width: p.width,
            height: p.height,
          })),
        };
      }
      if (cmd === "save_progress" || cmd === "close_book") return "saved";
      if (cmd === "ocr_status") {
        return {
          root: "/phase3",
          seq: 1,
          state: "idle",
          reason: null,
          pages: {},
          summary: {
            pages: CFG.pages.length,
            done: 0,
            failed: 0,
            pending: CFG.pages.length,
            skipped: 0,
            withText: 0,
          },
        };
      }
      if (cmd.startsWith("plugin:event|")) return callbackId++;
      return null;
    },
  };

  const urlOf = (input) => {
    if (typeof input === "string") return input;
    return input?.url ?? input?.href ?? "";
  };
  const origFetch = window.fetch.bind(window);
  window.fetch = async (input, init) => {
    const url = urlOf(input);
    const rec = { url, start: now(), end: null, ok: null, status: null };
    P3.fetches.push(rec);
    bump();
    try {
      const res = await origFetch(input, init);
      rec.end = now();
      rec.ok = res.ok;
      rec.status = res.status;
      bump();
      return res;
    } catch (e) {
      rec.end = now();
      rec.ok = false;
      rec.error = errStr(e);
      bump();
      throw e;
    }
  };

  if (typeof window.createImageBitmap === "function") {
    const origCIB = window.createImageBitmap.bind(window);
    window.createImageBitmap = async (blob, options) => {
      const rec = {
        options: options ? { ...options } : null,
        start: now(),
        end: null,
      };
      P3.decodes.push(rec);
      bump();
      try {
        const b = await origCIB(blob, options);
        rec.end = now();
        rec.width = b.width;
        rec.height = b.height;
        bump();
        return b;
      } catch (e) {
        rec.end = now();
        rec.error = errStr(e);
        bump();
        throw e;
      }
    };
  }

  const offscreenProto = window.OffscreenCanvas?.prototype;
  if (offscreenProto?.transferToImageBitmap) {
    const origTransfer = offscreenProto.transferToImageBitmap;
    window.OffscreenCanvas.prototype.transferToImageBitmap = function () {
      const b = origTransfer.call(this);
      P3.transfers.push({
        width: this.width,
        height: this.height,
        outWidth: b.width,
        outHeight: b.height,
        t: now(),
      });
      bump();
      return b;
    };
  }

  for (const name of ["WebGL2RenderingContext", "WebGLRenderingContext"]) {
    const C = window[name];
    if (!C?.prototype.getParameter) continue;
    const orig = C.prototype.getParameter;
    C.prototype.getParameter = function (p) {
      const v = orig.call(this, p);
      if (p === 0x0d33 && typeof v === "number") P3.maxTex.push(v);
      return v;
    };
  }

  if (typeof window.Worker === "function") {
    const RealWorker = window.Worker;
    const cleanMessage = (msg) => {
      if (!msg) return msg;
      if (msg.type === "decode") {
        return {
          type: msg.type,
          id: msg.id,
          url: msg.url,
          boxAspect: msg.boxAspect,
          texH: msg.texH,
          maxTex: msg.maxTex,
          paper: msg.paper,
        };
      }
      if (msg.type === "abort") return { type: "abort", id: msg.id };
      return { type: msg.type };
    };
    window.Worker = function (url, options) {
      const worker = new RealWorker(url, options);
      const rec = {
        url: String(url),
        created: now(),
        events: [],
        requests: [],
        replies: [],
        errors: [],
      };
      P3.workers.push(rec);
      bump();
      const origPost = worker.postMessage.bind(worker);
      worker.postMessage = function (msg, transfer) {
        rec.requests.push({ t: now(), msg: cleanMessage(msg) });
        bump();
        return origPost(msg, transfer);
      };
      const recordMessage = (ev) => {
        const d = ev.data;
        if (d?.__phase3) {
          rec.events.push({ t: now(), ...d.__phase3 });
          bump();
          return;
        }
        if (d) {
          rec.replies.push({
            t: now(),
            type: d.type,
            id: d.id,
            ok: d.ok,
            width: d.width,
            height: d.height,
            stage: d.stage,
            message: d.message,
          });
          bump();
        }
      };
      let appMessage = null;
      let appError = null;
      return new Proxy(worker, {
        get(target, prop) {
          if (prop === "onmessage") return appMessage;
          if (prop === "onerror") return appError;
          const value = Reflect.get(target, prop, target);
          return typeof value === "function" ? value.bind(target) : value;
        },
        set(target, prop, value) {
          if (prop === "onmessage") {
            appMessage = value;
            target.onmessage = function (ev) {
              recordMessage(ev);
              if (typeof value === "function") return value.call(this, ev);
              return undefined;
            };
            return true;
          }
          if (prop === "onerror") {
            appError = value;
            target.onerror = function (ev) {
              rec.errors.push({ t: now(), message: String(ev.message || ev.error || "worker error") });
              bump();
              if (typeof value === "function") return value.call(this, ev);
              return undefined;
            };
            return true;
          }
          return Reflect.set(target, prop, value);
        },
      });
    };
    window.Worker.prototype = RealWorker.prototype;
  }

  const normalizeUrl = (u) => {
    try {
      return new URL(u, location.href).pathname;
    } catch {
      return String(u).split("?")[0];
    }
  };
  const expectedUrls = () =>
    new Set(CFG.pages.map((p) => `/fixtures/${CFG.bookDir}/${p.file}`));

  const fixtureFetchesComplete = () => {
    const expected = expectedUrls();
    const got = new Map();
    for (const f of P3.fetches) {
      const p = normalizeUrl(f.url);
      if (expected.has(p) && f.end !== null && f.ok) got.set(p, "main");
    }
    for (const w of P3.workers) {
      for (const e of w.events) {
        const p = e.url ? normalizeUrl(e.url) : "";
        if (e.kind === "fetch" && e.state === "end" && e.ok && expected.has(p)) got.set(p, "worker");
      }
    }
    return got;
  };

  const workerActiveOps = (w) => {
    const active = new Set();
    for (const e of w.events) {
      if (e.kind === "fetch" || e.kind === "cib") {
        const key = `${e.kind}:${e.id}`;
        if (e.state === "start") active.add(key);
        else active.delete(key);
      }
    }
    return active.size;
  };

  const inflight = () => {
    let n = 0;
    for (const f of P3.fetches) if (f.end === null) n++;
    for (const d of P3.decodes) if (d.end === null) n++;
    for (const w of P3.workers) n += workerActiveOps(w);
    return n;
  };

  const workerReady = () =>
    P3.workers.some((w) => w.replies.some((r) => r.type === "ready" && r.ok === true));

  const workerPageUrls = () => {
    const urls = new Set();
    for (const w of P3.workers) {
      const byId = new Map();
      for (const r of w.requests) {
        const m = r.msg;
        if (m?.type === "decode" && m.id != null && m.url) byId.set(m.id, normalizeUrl(m.url));
      }
      for (const reply of w.replies) {
        if (reply.type === "page" && byId.has(reply.id)) urls.add(byId.get(reply.id));
      }
    }
    return urls;
  };

  const baseStatus = () => ({
    ready: document.querySelector(".reader__canvas")?.dataset.ready ?? null,
    turning: document.querySelector(".reader")?.dataset.turning ?? null,
    indicator: document.querySelector(".reader__indicator")?.textContent?.trim() ?? null,
    loaded: fixtureFetchesComplete().size,
    inflight: inflight(),
    workerReady: workerReady(),
    workerPages: workerPageUrls().size,
    workerErrors: P3.workers.reduce((n, w) => n + w.replies.filter((r) => r.type === "error").length + w.errors.length, 0),
    workers: P3.workers.length,
    activity: P3.activity,
    jsErrors: P3.jsErrors.length,
    consoleErrors: P3.consoleErrors.length,
  });

  const snapshot = () => ({
    cfg: CFG,
    userAgent: navigator.userAgent,
    viewport: {
      width: window.innerWidth,
      height: window.innerHeight,
      dpr: window.devicePixelRatio,
      screenWidth: screen.width,
      screenHeight: screen.height,
    },
    indicator: document.querySelector(".reader__indicator")?.textContent?.trim() ?? null,
    turning: document.querySelector(".reader")?.dataset.turning ?? null,
    ready: document.querySelector(".reader__canvas")?.dataset.ready ?? null,
    maxTexStandalone: (() => {
      try {
        const c = document.createElement("canvas");
        const gl = c.getContext("webgl2");
        return gl ? gl.getParameter(gl.MAX_TEXTURE_SIZE) : null;
      } catch (e) {
        return errStr(e);
      }
    })(),
    loads: Array.from(fixtureFetchesComplete().entries()),
    fetches: P3.fetches,
    decodes: P3.decodes,
    transfers: P3.transfers,
    workers: P3.workers,
    maxTex: P3.maxTex,
    jsErrors: P3.jsErrors,
    consoleErrors: P3.consoleErrors,
    elapsedMs: performance.now() - P3.startedAt,
  });

  window.__phase3Status = () => JSON.stringify(baseStatus());
  window.__phase3Snapshot = () => JSON.stringify(snapshot());

  if (CFG.mode === "prefetch") {
    const sleepMs = (ms) => new Promise((resolve) => window.setTimeout(resolve, ms));
    const waitFor = async (pred, label) => {
      for (let i = 0; i < 600; i++) {
        if (pred(baseStatus())) return;
        await sleepMs(50);
      }
      throw new Error("AUTO_TURN_ERROR timeout waiting for " + label);
    };
    const statusReady = (s, indicator, loaded, workerPages) =>
      s.ready === "true" &&
      s.turning === "false" &&
      s.indicator === indicator &&
      s.loaded >= loaded &&
      s.inflight === 0 &&
      s.workerPages >= workerPages;
    const pressRight = () =>
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    void (async () => {
      try {
        await waitFor((s) => statusReady(s, "page 1 of 12", 4, 3), "spread 0");
        pressRight();
        await waitFor((s) => s.turning === "true" || s.indicator === "pages 2–3 of 12", "turn 1");
        await waitFor((s) => statusReady(s, "pages 2–3 of 12", 6, 5), "spread 1");
        pressRight();
        await waitFor((s) => s.turning === "true" || s.indicator === "pages 4–5 of 12", "turn 2");
        await waitFor((s) => statusReady(s, "pages 4–5 of 12", 8, 7), "spread 2");
        console.log("AUTO_TURN_DONE");
      } catch (err) {
        console.error(String(err));
      }
    })();
  }
})();
