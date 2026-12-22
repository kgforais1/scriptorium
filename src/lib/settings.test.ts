import { describe, expect, it } from "vitest";
import {
  DEFAULT_TEXT_SETTINGS,
  DEFAULT_THRESHOLD,
  loadTextSettings,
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
