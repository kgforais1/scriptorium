// The reader scenarios from plans/2026-12-21-e2e-smoke-testing.md, driven through the real
// Tauri IPC on Linux and Windows. They assert DOM state, not screenshots.

import { $, browser, expect } from "@wdio/globals";

const indicator = () => $(".reader__indicator");
const textButton = () => $(".reader__ocr > button");

describe("the reader", () => {
  it("opens the seeded book", async () => {
    await (await indicator()).waitForDisplayed();
    expect(await (await indicator()).getText()).toMatch(/page/);
  });

  it("turns a page", async () => {
    const before = await (await indicator()).getText();
    await browser.keys(["ArrowRight"]);
    await browser.waitUntil(async () => (await (await indicator()).getText()) !== before);
  });

  it("searches and jumps to a hit", async () => {
    const before = await (await indicator()).getText();
    const field = await $(".reader__search-input");
    await field.click();
    await field.setValue("page 2");
    const option = await $('[role="option"]');
    await option.waitForDisplayed();
    await option.click();
    await browser.waitUntil(async () => (await (await indicator()).getText()) !== before);
  });

  it("opens the text panel", async () => {
    await (await textButton()).click();
    await (await $('[role="menuitem"]')).click();
    const panel = await $(".reader__panel--text");
    await panel.waitForDisplayed();
    expect(await panel.getAttribute("data-open")).toBe("true");
  });

  it("toggles select text", async () => {
    await (await textButton()).click();
    const toggle = await $('[role="menuitemcheckbox"]');
    const before = await toggle.getAttribute("aria-checked");
    await toggle.click();
    await (await textButton()).click();
    const after = await (await $('[role="menuitemcheckbox"]')).getAttribute("aria-checked");
    expect(after).not.toBe(before);
  });
});
