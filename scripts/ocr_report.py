#!/usr/bin/env python3
"""Render a calibration run as the plain-text table an operator reads.

The scorer computes the numbers; this module only lays them out. Keeping the two apart means
a change to a column heading cannot reach the measurement, and the scorer stays close to the
600-line soft cap.
"""

from __future__ import annotations

from typing import Any, Dict, Optional, Sequence, Tuple

__all__ = ["format_calibration_report"]


def _cell(value: Optional[float]) -> str:
    """Format a rate for the table, using N/A when its denominator was zero."""
    return "N/A" if value is None else f"{value:.2%}"


def _interval(value: Optional[float], interval: Optional[Tuple[float, float]]) -> str:
    """Format a rate with its interval, using N/A when either is undefined."""
    if value is None or interval is None:
        return "N/A"
    return f"{value:.2%} ({interval[0]:.2%}-{interval[1]:.2%})"


def _format_row(row: Dict[str, Any]) -> str:
    """Render one measured row: counts, denominators, and both interval-bearing rates."""
    catch = _interval(row["catch_rate"], row["intervals"]["catch_rate"])
    flagged = _interval(row["flagged_rate"], row["intervals"]["flagged_rate"])
    return (
        f"  {row.get('book', 'overall')}: TP {row['tp']}, FN {row['fn']}, FP {row['fp']}, "
        f"errors {row['total_errors']}, OCR words {row['ocr_words']}, "
        f"catch {catch}, flagged {flagged}"
    )


def _format_section(title: str, section: Dict[str, Any]) -> Sequence[str]:
    """Render a section's overall row followed by one row per book."""
    rows = ["", title, _format_row(section["overall"])]
    rows.extend(_format_row(book) for book in section["books"])
    return rows


def _format_lines(title: str, lines: Sequence[str]) -> Sequence[str]:
    """List every line in a running-head decision, or say there were none."""
    if not lines:
        return ["", title, "  (none)"]
    return ["", title] + [f"  {line}" for line in lines]


def format_calibration_report(result: Dict[str, Any]) -> str:
    """Render a run: the 0.05 table, the chosen cutoff, and per-book sections."""
    head = (
        f"{'threshold':<10}{'wrong flagged':>14}{'errors missed':>15}"
        f"{'right flagged':>14}{'F2':>8}{'catch rate':>12}{'flagged rate':>14}"
    )
    rows = [head, "-" * len(head)]
    for row in result["table"]:
        rows.append(
            f"{row['threshold']:<10.2f}{row['tp']:>14d}{row['fn']:>15d}{row['fp']:>14d}"
            f"{row['f2']:>8.4f}{_cell(row['catch_rate']):>12}{_cell(row['flagged_rate']):>14}"
        )
    rows.append("")
    rows.append(f"Chosen threshold: {result['threshold']:.4f}")
    rows.extend(_format_section("Calibration set", result["calibration"]))
    rows.extend(_format_section("Spike set", result["spike"]))
    rows.extend(_format_lines("Removed running-head lines", result.get("removed_lines", [])))
    rows.extend(_format_lines("Reviewer-approved removals", result.get("marked_lines", [])))
    rows.extend(_format_lines("Reviewer marks that matched no line", result.get("stale_marks", [])))
    rows.extend(
        _format_lines("Ambiguous edge lines kept for review", result.get("review_lines", []))
    )
    return "\n".join(rows)
