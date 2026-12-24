import { describe, expect, it } from "vitest";
import {
  DEFAULT_PANE_LAYOUT,
  DEFAULT_READER_LAYOUT_SETTINGS,
  DEFAULT_TEXT_SETTINGS,
  DEFAULT_THRESHOLD,
  layoutSettingsKey,
  loadReaderLayoutSettings,
  loadTextSettings,
  saveReaderLayoutSettings,
  saveTextSettings,
  textSettingsKey,
} from "./settings";

function memoryStorage() {
  const data = new Map<string, string>();
  return {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => {
      data.set(key, value);
    },
    data,
  };
}

describe("text settings", () => {
  it("defaults to a closed panel, published view, highlighting off, and the calibrated threshold", () => {
    expect(DEFAULT_THRESHOLD).toBeCloseTo(0.9313, 4);
    expect(DEFAULT_TEXT_SETTINGS).toMatchObject({
      open: false,
      selectText: false,
      highlight: false,
      view: "published",
    });
    expect(DEFAULT_TEXT_SETTINGS.threshold).toBeCloseTo(0.9313, 4);
  });

  it("keys settings by the canonical root and book id", () => {
    const store = memoryStorage();
    const first = { ...DEFAULT_TEXT_SETTINGS, open: true, highlight: true, threshold: 0.8 };
    const second = { ...DEFAULT_TEXT_SETTINGS, threshold: 0.5 };
    saveTextSettings("/Books/A", "one", first, store);
    saveTextSettings("/Books/B", "one", second, store);
    saveTextSettings("/Books/A", "two", second, store);
    expect(textSettingsKey("/Books/A/", "one")).toBe(textSettingsKey("/Books/A", "one"));
    expect(loadTextSettings("/Books/A", "one", store)).toEqual(first);
    expect(loadTextSettings("/Books/A/", "one", store)).toEqual(first);
    expect(loadTextSettings("/Books/B", "one", store)).toEqual(second);
    expect(loadTextSettings("/Books/A", "two", store)).toEqual(second);
  });

  it("keeps distinct POSIX roots distinct and normalizes only Windows roots", () => {
    expect(textSettingsKey(String.raw`/srv/A\B`, "one")).not.toBe(
      textSettingsKey("/srv/A/B", "one"),
    );
    expect(textSettingsKey("C:\\Books\\A", "one")).toBe(
      textSettingsKey("C:/Books/A", "one"),
    );
    expect(textSettingsKey("C:\\Books\\A\\", "one")).toBe(
      textSettingsKey("C:/Books/A", "one"),
    );
    expect(textSettingsKey("\\\\server\\share\\book", "one")).toBe(
      textSettingsKey("//server/share/book", "one"),
    );
    const store = memoryStorage();
    const settings = { ...DEFAULT_TEXT_SETTINGS, open: true };
    saveTextSettings(String.raw`/srv/A\B`, "one", settings, store);
    expect(loadTextSettings(String.raw`/srv/A\B`, "one", store)).toEqual(settings);
    expect(loadTextSettings("/srv/A/B", "one", store)).toEqual(DEFAULT_TEXT_SETTINGS);
  });

  it("round-trips threshold, view, and the select-text toggle", () => {
    const store = memoryStorage();
    const settings = {
      open: true,
      selectText: true,
      highlight: true,
      threshold: 0.75,
      view: "ocr" as const,
    };
    saveTextSettings("/r", "b", settings, store);
    expect(loadTextSettings("/r", "b", store)).toEqual(settings);
  });

  it("falls back to defaults for malformed or out-of-range stored data", () => {
    const store = memoryStorage();
    store.setItem(textSettingsKey("/r", "b"), "{not json");
    expect(loadTextSettings("/r", "b", store)).toEqual(DEFAULT_TEXT_SETTINGS);
    store.setItem(
      textSettingsKey("/r", "b"),
      JSON.stringify({ threshold: "high", highlight: "yes", open: 1, view: "other" }),
    );
    expect(loadTextSettings("/r", "b", store)).toEqual(DEFAULT_TEXT_SETTINGS);
    store.setItem(textSettingsKey("/r", "b"), JSON.stringify({ threshold: 2, view: "ocr" }));
    expect(loadTextSettings("/r", "b", store)).toMatchObject({ threshold: 1, view: "ocr" });
    store.setItem(textSettingsKey("/r", "b"), JSON.stringify({ threshold: -1 }));
    expect(loadTextSettings("/r", "b", store).threshold).toBe(0);
  });

  it("ignores storage failures without throwing", () => {
    const brokenRead = {
      getItem: () => {
        throw new Error("denied");
      },
    };
    const brokenWrite = {
      setItem: () => {
        throw new Error("full");
      },
    };
    expect(loadTextSettings("/r", "b", brokenRead)).toEqual(DEFAULT_TEXT_SETTINGS);
    expect(() => saveTextSettings("/r", "b", DEFAULT_TEXT_SETTINGS, brokenWrite)).not.toThrow();
  });
});

describe("reader layout settings", () => {
  it("defaults both panes closed on the right", () => {
    expect(DEFAULT_PANE_LAYOUT).toEqual({ open: false, dock: "right" });
    expect(DEFAULT_READER_LAYOUT_SETTINGS).toEqual({
      notes: { open: false, dock: "right" },
      text: { open: false, dock: "right" },
    });
    const store = memoryStorage();
    expect(loadReaderLayoutSettings("/r", "b", store)).toEqual(DEFAULT_READER_LAYOUT_SETTINGS);
  });

  it("keys layout by canonical root and book id with the same encoding as text settings", () => {
    expect(layoutSettingsKey("C:\\Books\\A\\", "one")).toBe(
      layoutSettingsKey("C:/Books/A", "one"),
    );
    expect(layoutSettingsKey(String.raw`/srv/A\B`, "one")).not.toBe(
      layoutSettingsKey("/srv/A/B", "one"),
    );
    const store = memoryStorage();
    saveReaderLayoutSettings(
      "/Books/A",
      "one",
      { notes: { open: true, dock: "left" }, text: { open: false, dock: "bottom" } },
      store,
    );
    saveReaderLayoutSettings(
      "/Books/A/",
      "one",
      { notes: { open: true, dock: "left" }, text: { open: false, dock: "bottom" } },
      store,
    );
    expect(store.data.get(layoutSettingsKey("/Books/A", "one"))).toBeDefined();
    expect(loadReaderLayoutSettings("/Books/A/", "one", store)).toEqual({
      notes: { open: true, dock: "left" },
      text: { open: false, dock: "bottom" },
    });
    expect(loadReaderLayoutSettings("/Books/B", "one", store)).toEqual(
      DEFAULT_READER_LAYOUT_SETTINGS,
    );
    expect(loadReaderLayoutSettings("/Books/A", "two", store)).toEqual(
      DEFAULT_READER_LAYOUT_SETTINGS,
    );
  });

  it("keeps chosen pane sizes and drops invalid ones", () => {
    const store = memoryStorage();
    const panes = {
      notes: { open: true, dock: "left" as const },
      text: { open: true, dock: "bottom" as const },
    };
    const sizes = { left: 300, bottom: 200, split: 0.6 };
    saveReaderLayoutSettings("/r", "b", { ...panes, sizes }, store);
    expect(loadReaderLayoutSettings("/r", "b", store)).toEqual({ ...panes, sizes });
    store.setItem(
      layoutSettingsKey("/r", "b"),
      JSON.stringify({ ...panes, sizes: { left: "wide", right: -4, bottom: null, split: 3 } }),
    );
    expect(loadReaderLayoutSettings("/r", "b", store)).toEqual(panes);
  });

  it("sanitizes malformed or partially invalid stored layouts", () => {
    const store = memoryStorage();
    store.setItem(layoutSettingsKey("/r", "b"), "{not json");
    expect(loadReaderLayoutSettings("/r", "b", store)).toEqual(DEFAULT_READER_LAYOUT_SETTINGS);
    store.setItem(
      layoutSettingsKey("/r", "b"),
      JSON.stringify({
        notes: { open: "yes", dock: "top" },
        text: { open: true, dock: "left" },
      }),
    );
    expect(loadReaderLayoutSettings("/r", "b", store)).toEqual({
      notes: { open: false, dock: "right" },
      text: { open: true, dock: "left" },
    });
    store.setItem(layoutSettingsKey("/r", "b"), JSON.stringify({ notes: null }));
    expect(loadReaderLayoutSettings("/r", "b", store)).toEqual(DEFAULT_READER_LAYOUT_SETTINGS);
  });

  it("migrates legacy TextSettings.open and saves the layout on first load", () => {
    const store = memoryStorage();
    saveTextSettings("/r", "b", { ...DEFAULT_TEXT_SETTINGS, open: true, highlight: true }, store);
    expect(store.data.get(layoutSettingsKey("/r", "b"))).toBeUndefined();
    const layout = loadReaderLayoutSettings("/r", "b", store);
    expect(layout).toEqual({
      notes: { open: false, dock: "right" },
      text: { open: true, dock: "right" },
    });
    expect(store.data.get(layoutSettingsKey("/r", "b"))).toBe(JSON.stringify(layout));
    // Once the layout exists, a changed legacy open must not re-migrate the pane.
    saveTextSettings("/r", "b", { ...DEFAULT_TEXT_SETTINGS, open: false }, store);
    expect(store.data.get(layoutSettingsKey("/r", "b"))).toBe(JSON.stringify(layout));
    expect(loadReaderLayoutSettings("/r", "b", store).text.open).toBe(true);
  });

  it("treats a corrupt layout as missing, migrating legacy open and healing the key", () => {
    const store = memoryStorage();
    saveTextSettings("/r", "b", { ...DEFAULT_TEXT_SETTINGS, open: true }, store);
    store.setItem(layoutSettingsKey("/r", "b"), "{corrupt");
    const layout = loadReaderLayoutSettings("/r", "b", store);
    expect(layout).toEqual({
      notes: { open: false, dock: "right" },
      text: { open: true, dock: "right" },
    });
    expect(store.data.get(layoutSettingsKey("/r", "b"))).toBe(JSON.stringify(layout));
  });

  it("heals parseable-but-invalid layouts and migrates legacy open for non-objects", () => {
    const store = memoryStorage();
    saveTextSettings("/r", "b", { ...DEFAULT_TEXT_SETTINGS, open: true }, store);
    store.setItem(layoutSettingsKey("/r", "b"), "null");
    expect(loadReaderLayoutSettings("/r", "b", store)).toEqual({
      notes: { open: false, dock: "right" },
      text: { open: true, dock: "right" },
    });
    expect(JSON.parse(store.data.get(layoutSettingsKey("/r", "b")) ?? "null")).toEqual({
      notes: { open: false, dock: "right" },
      text: { open: true, dock: "right" },
    });
    store.setItem(layoutSettingsKey("/r", "b"), JSON.stringify({ notes: { open: true, dock: "top" } }));
    expect(loadReaderLayoutSettings("/r", "b", store)).toEqual({
      notes: { open: true, dock: "right" },
      text: { open: false, dock: "right" },
    });
    expect(JSON.parse(store.data.get(layoutSettingsKey("/r", "b")) ?? "null")).toEqual({
      notes: { open: true, dock: "right" },
      text: { open: false, dock: "right" },
    });
  });

  it("ignores storage failures when loading or saving layout", () => {
    const brokenRead = {
      getItem: () => {
        throw new Error("denied");
      },
      setItem: () => {
        throw new Error("denied");
      },
    };
    const brokenWrite = {
      getItem: () => null,
      setItem: () => {
        throw new Error("full");
      },
    };
    expect(loadReaderLayoutSettings("/r", "b", brokenRead)).toEqual(
      DEFAULT_READER_LAYOUT_SETTINGS,
    );
    expect(() =>
      saveReaderLayoutSettings("/r", "b", DEFAULT_READER_LAYOUT_SETTINGS, brokenWrite),
    ).not.toThrow();
  });
});

describe("text settings with a layout present", () => {
  it("omits open once layout exists, even if a legacy value was stored", () => {
    const store = memoryStorage();
    saveTextSettings("/r", "b", { ...DEFAULT_TEXT_SETTINGS, open: true, highlight: true }, store);
    loadReaderLayoutSettings("/r", "b", store);
    saveTextSettings(
      "/r",
      "b",
      { ...DEFAULT_TEXT_SETTINGS, open: false, highlight: false, view: "ocr", threshold: 0.8 },
      store,
    );
    const stored = JSON.parse(store.data.get(textSettingsKey("/r", "b")) ?? "{}") as Record<
      string,
      unknown
    >;
    expect(stored).toEqual({
      selectText: false,
      highlight: false,
      threshold: 0.8,
      view: "ocr",
    });
    expect("open" in stored).toBe(false);
  });

  it("omits open from the text payload when none was stored and layout exists", () => {
    const store = memoryStorage();
    saveReaderLayoutSettings("/r", "b", DEFAULT_READER_LAYOUT_SETTINGS, store);
    saveTextSettings("/r", "b", { ...DEFAULT_TEXT_SETTINGS, highlight: true }, store);
    const stored = JSON.parse(store.data.get(textSettingsKey("/r", "b")) ?? "{}") as Record<
      string,
      unknown
    >;
    expect(stored).toEqual({
      selectText: false,
      highlight: true,
      threshold: DEFAULT_THRESHOLD,
      view: "published",
    });
    expect("open" in stored).toBe(false);
  });
});
