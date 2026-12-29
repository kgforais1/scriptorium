/* global self, performance */
(() => {
  const post = (m) => {
    try {
      self.postMessage({ __phase3: m });
    } catch (e) {
      void e;
    }
  };
  let nextId = 1;
  if (typeof self.fetch === "function") {
    const origFetch = self.fetch.bind(self);
    self.fetch = async (input, init) => {
      const id = nextId++;
      const url = typeof input === "string" ? input : (input && input.url) || String(input);
      post({ kind: "fetch", id, state: "start", url, t: performance.now() });
      try {
        const res = await origFetch(input, init);
        post({ kind: "fetch", id, state: "end", url, ok: res.ok, status: res.status, t: performance.now() });
        return res;
      } catch (e) {
        post({
          kind: "fetch",
          id,
          state: "error",
          url,
          message: e instanceof Error ? `${e.name}: ${e.message}` : String(e),
          t: performance.now(),
        });
        throw e;
      }
    };
  }
  if (typeof self.createImageBitmap === "function") {
    const origCIB = self.createImageBitmap.bind(self);
    self.createImageBitmap = async (blob, options) => {
      const id = nextId++;
      let opts = null;
      if (options) {
        try {
          opts = JSON.parse(JSON.stringify(options));
        } catch (e) {
          opts = null;
          void e;
        }
      }
      post({ kind: "cib", id, state: "start", options: opts, t: performance.now() });
      try {
        const b = await origCIB(blob, options);
        post({
          kind: "cib",
          id,
          state: "end",
          width: b.width,
          height: b.height,
          t: performance.now(),
        });
        return b;
      } catch (e) {
        post({
          kind: "cib",
          id,
          state: "error",
          message: e instanceof Error ? `${e.name}: ${e.message}` : String(e),
          t: performance.now(),
        });
        throw e;
      }
    };
  }
  if (
    typeof self.OffscreenCanvas === "function" &&
    self.OffscreenCanvas.prototype.transferToImageBitmap
  ) {
    const origTransfer = self.OffscreenCanvas.prototype.transferToImageBitmap;
    self.OffscreenCanvas.prototype.transferToImageBitmap = function () {
      const b = origTransfer.call(this);
      post({
        kind: "transfer",
        width: b.width,
        height: b.height,
        t: performance.now(),
      });
      return b;
    };
  }
})();
