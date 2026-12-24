// The reader scenarios from
// plans/archive/completed/2026-12-21-e2e-smoke-testing.md, driven through the real Tauri
// IPC on Linux and Windows. They assert DOM state, not screenshots. Order matters: each
// scenario builds on the page or panel the previous one leaves.

import { $, $$, browser } from "@wdio/globals";
// Loads WebdriverIO's type augmentation for the browser commands.
import type {} from "webdriverio";

/** A plain assertion: the runner's expect is not typed as callable here. */
function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

const indicator = () => $(".reader__indicator");
const textButton = () => $(".reader__ocr > button");

/** The Text menu's item with this visible label; the menu has several menu items. */
async function menuItem(label: string) {
  const items = await $$('[role="menuitem"]');
  for (let index = 0; index < items.length; index += 1) {
    if ((await items[index].getText()) === label) return items[index];
  }
  throw new Error(`menu item not found: ${label}`);
}

describe("the reader", () => {
  before(async () => {
    // The reader needs WebGL2; headless WebKitGTK only has it through Mesa llvmpipe.
    const supported = await browser.execute(() => {
      const canvas = document.createElement("canvas");
      return canvas.getContext("webgl2") !== null;
    });
    assert(supported === true, "no WebGL2 on this runner (needs Mesa software GL under Xvfb)");
  });

  it("opens the seeded book", async () => {
    await (await indicator()).waitForDisplayed();
    const text = await (await indicator()).getText();
    assert(/page/.test(text), "the indicator names a page");
    assert(text.includes("of 4"), `the indicator shows the seeded book's 4 pages: ${text}`);
  });

  it("turns a page", async () => {
    const before = await (await indicator()).getText();
    await browser.keys(["ArrowRight"]);
    await browser.waitUntil(async () => (await (await indicator()).getText()) !== before);
  });

  it("searches and jumps to the hit's page", async () => {
    const field = await $(".reader__search-input");
    await field.click();
    // Page 3 sits alone on the last spread, one spread past the page-2 spread above.
    await field.setValue("page 3");
    const option = await $('[role="option"]');
    await option.waitForDisplayed();
    await option.click();
    await browser.waitUntil(
      async () => (await (await indicator()).getText()) === "page 4 of 4",
      { timeoutMsg: "the jump did not land on page 4's spread" },
    );
  });

  it("toggles select text", async () => {
    await (await textButton()).click();
    const toggle = await $('[role="menuitemcheckbox"]');
    const before = await toggle.getAttribute("aria-checked");
    const expected = before === "true" ? "false" : "true";
    const layer = await $(".reader__text-layer");
    await toggle.click();
    // The click closes the menu, so reopen it and wait for the state to read back on the
    // menu and the reader's text layer.
    await (await textButton()).click();
    await browser.waitUntil(
      async () =>
        (await (await $('[role="menuitemcheckbox"]')).getAttribute("aria-checked")) ===
          expected && (await layer.getAttribute("data-select")) === expected,
      { timeoutMsg: "the select state did not flip on the menu and text layer" },
    );
    // Close the menu again so the next scenario starts from a known state.
    await browser.keys(["Escape"]);
  });

  it("opens the text panel on the page", async () => {
    await (await textButton()).click();
    await (await menuItem("Show text")).click();
    const panel = await $(".reader__panel--text");
    await panel.waitForDisplayed();
    assert((await panel.getAttribute("data-open")) === "true", "the text panel is open");
    // The panel appears before its text arrives, so wait for the text itself.
    await browser.waitUntil(
      async () => (await panel.getText()).includes("page 3"),
      { timeoutMsg: "the panel never showed the jumped page's text (\"page 3\")" },
    );
  });
});
