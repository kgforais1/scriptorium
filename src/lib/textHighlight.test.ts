import { describe, expect, it } from "vitest";
import type { OcrLayerView } from "./bookTypes";
import { formatThreshold, highlightSummary, isWordFlagged } from "./textHighlight";

function layer(confs: number[]): OcrLayerView {
  return {
    engine: "test",
    generatedAt: "2026-12-14T00:00:00Z",
    runId: "r1",
    imageSha256: "a".repeat(64),
    text: "words",
    lines: [
      {
        bbox: [0, 0, 1, 1],
        words: confs.map((conf, index) => ({
          text: `w${index}`,
          bbox: [index * 0.1, 0, 0.1, 0.1],
          conf,
        })),
      },
    ],
  };
}

describe("confidence highlighting", () => {
  it("flags words strictly below the threshold, not equal", () => {
    expect(isWordFlagged(0.93, 0.9313)).toBe(true);
    expect(isWordFlagged(0.9313, 0.9313)).toBe(false);
    expect(isWordFlagged(0.99, 0.9313)).toBe(false);
  });

  it("counts flagged words and their percentage from stored conf", () => {
    const summary = highlightSummary(layer([0.5, 0.9313, 0.99, 0.2]), 0.9313);
    expect(summary).toEqual({ total: 4, flagged: 2, percentage: 50 });
    expect(highlightSummary(layer([]), 0.9313)).toEqual({ total: 0, flagged: 0, percentage: 0 });
    expect(highlightSummary(null, 0.9313)).toEqual({ total: 0, flagged: 0, percentage: 0 });
  });

  it("formats the threshold to four decimals", () => {
    expect(formatThreshold(0.9313)).toBe("0.9313");
    expect(formatThreshold(0.8)).toBe("0.8000");
  });
});
