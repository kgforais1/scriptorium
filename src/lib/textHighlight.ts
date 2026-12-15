//! Pure confidence-highlight rules: words with `conf < threshold` are flagged.

import type { OcrLayerView } from "./bookTypes";

/** The threshold text shown beside the slider. */
export function formatThreshold(threshold: number): string {
  return threshold.toFixed(4);
}

/**
 * Tells whether one OCR word is flagged at a threshold.
 *
 * @param conf - The stored word confidence, 0–1.
 * @param threshold - The active threshold.
 * @returns True when `conf` is strictly below `threshold`.
 */
export function isWordFlagged(conf: number, threshold: number): boolean {
  return conf < threshold;
}

/** The flagged and total word counts for one OCR layer. */
export interface HighlightSummary {
  /** Every word in the OCR layer. */
  total: number;
  /** Words strictly below the threshold. */
  flagged: number;
  /** Flagged share, 0–100. */
  percentage: number;
}

/**
 * Counts the words an OCR layer has and how many fall below the threshold.
 *
 * @param layer - The OCR layer, or null.
 * @param threshold - The active threshold.
 * @returns Total, flagged, and percentage.
 */
export function highlightSummary(
  layer: OcrLayerView | null,
  threshold: number,
): HighlightSummary {
  if (layer === null) {
    return { total: 0, flagged: 0, percentage: 0 };
  }
  let total = 0;
  let flagged = 0;
  for (const line of layer.lines) {
    for (const word of line.words) {
      total += 1;
      if (isWordFlagged(word.conf, threshold)) {
        flagged += 1;
      }
    }
  }
  return {
    total,
    flagged,
    percentage: total === 0 ? 0 : (flagged / total) * 100,
  };
}
