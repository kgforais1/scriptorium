import { describe, expect, it } from "vitest";
import { settleFor, type Drag } from "./gesture";
import { makeBook } from "./geometry";
import { easeOut } from "./math";
import { TurnMachine, type TurnHost } from "./turnMachine";

function setup(nLeaf: number, opts: { reduced?: boolean; start?: number } = {}) {
  const log: string[] = [];
  const host: TurnHost = {
    stacks: (Ln, Rn, lp, rp) => log.push(`stacks ${Ln} ${Rn} ${lp} ${rp}`),
    rest: (s) => log.push(`rest ${s}`),
    changed: () => log.push("changed"),
    settled: () => log.push("settled"),
    fade: (from) => log.push(`fade ${from}`),
  };
  const m = new TurnMachine(makeBook(1.4, nLeaf), nLeaf, host, opts.reduced ?? false, opts.start ?? 0);
  // Runs the clock until nothing moves, like the frame loop does.
  const settle = () => {
    for (let i = 0; i < 400 && m.turn; i++) m.step(0.05);
  };
  return { m, log, settle };
}

describe("TurnMachine", () => {
  it("clamps the start spread into the book", () => {
    expect(setup(3, { start: 99 }).m.spread).toBe(3);
    expect(setup(3, { start: -2 }).m.spread).toBe(0);
  });

  it("turns forward one spread and reports it", () => {
    const { m, settle } = setup(3);
    m.go(1);
    expect(m.turning).toBe(true);
    expect(m.spread).toBe(0);
    settle();
    expect(m.turning).toBe(false);
    expect(m.spread).toBe(1);
  });

  it("turns backward", () => {
    const { m, settle } = setup(3, { start: 2 });
    m.go(-1);
    settle();
    expect(m.spread).toBe(1);
  });

  it("is a no-op past either end", () => {
    const a = setup(2);
    a.m.go(-1);
    expect(a.m.turn).toBeNull();
    const b = setup(2, { start: 2 });
    b.m.go(1);
    expect(b.m.turn).toBeNull();
    expect(b.log).toEqual([]);
  });

  it("queues navigation during a turn and applies it after", () => {
    const { m, settle } = setup(5);
    m.go(1);
    m.go(1);
    expect(m.queued).toBe(1);
    settle();
    expect(m.spread).toBe(2);
    expect(m.queued).toBe(0);
  });

  it("caps the queue at two steps", () => {
    const { m, settle } = setup(8);
    for (let i = 0; i < 6; i++) m.go(1);
    expect(m.queued).toBe(2);
    settle();
    expect(m.spread).toBe(3);
  });

  it("drops the queue when a step would pass the end of the book", () => {
    const { m, settle } = setup(2, { start: 1 });
    m.go(1);
    m.go(1);
    m.go(1);
    settle();
    expect(m.spread).toBe(2);
    expect(m.queued).toBe(0);
    expect(m.turn).toBeNull();
  });

  it("cancels opposite steps in the queue", () => {
    const { m, settle } = setup(5, { start: 2 });
    m.go(1);
    m.go(1);
    m.go(-1);
    settle();
    expect(m.spread).toBe(4 - 1);
  });

  it("drops navigation during an active drag", () => {
    const { m } = setup(5);
    m.beginTurn(1, "drag", 0.5);
    m.dragging = true;
    m.go(1);
    m.goTo(4);
    expect(m.queued).toBe(0);
    expect(m.turn?.kind).toBe("drag");
  });

  // A drag held past the far edge arrives at the target before the release, so the settle
  // animates from the target to itself: the leaf never moves and finishTurn swaps it for the
  // rebuilt stacks with no motion to mask the shading step (the reported bug, both directions).
  describe("release at the far end", () => {
    // The release decision goes through the real path: `gesture.settleFor` picks the target, the
    // duration, and the easing from the drag exactly as `PointerInput.onRelease` does before it
    // calls `animateTo`, and the assertions on those three below fail if the wiring picks the
    // wrong one. Setting T.t and calling animateTo directly would pass whatever the release
    // decided, so the outcome is pinned as well as the animation.
    const heldDrag: Drag = { id: 1, sx: 0, sy: 0, x0: 0.9, lx: 0.9, lt: 0, vx: 0, moved: true };
    const held = (m: TurnMachine, dir: 1 | -1, t: 0 | 1) => {
      const T = m.beginTurn(dir, "drag")!;
      T.t = t;
      const s = settleFor(T, heldDrag, "pointerup");
      expect(s.target).toBe(t);
      expect(s.dur).toBeCloseTo(0.3);
      expect(s.ease).toBe(easeOut);
      m.animateTo(s.target, s.dur, s.ease);
      return T;
    };

    it("settles a held forward drag with no travel left and no frame moving the leaf", () => {
      const { m, log } = setup(3);
      const T = held(m, 1, 1);
      const at: number[] = [];
      for (let i = 0; i < 6; i++) {
        m.step(0.05);
        at.push(T.t);
        if (i < 5) {
          expect(m.spread).toBe(0);
          expect(m.turn).toBe(T);
        }
      }
      expect(at).toEqual([1, 1, 1, 1, 1, 1]);
      expect(m.spread).toBe(1);
      expect(m.turn).toBeNull();
      expect(m.turning).toBe(false);
      expect(log).toContain("rest 1");
    });

    it("settles a held backward drag at t = 0 the same way", () => {
      const { m, log } = setup(3, { start: 2 });
      const T = held(m, -1, 0);
      const at: number[] = [];
      for (let i = 0; i < 6; i++) {
        m.step(0.05);
        at.push(T.t);
        if (i < 5) {
          expect(m.spread).toBe(2);
          expect(m.turn).toBe(T);
        }
      }
      expect(at).toEqual([0, 0, 0, 0, 0, 0]);
      expect(m.spread).toBe(1);
      expect(m.turn).toBeNull();
      expect(m.turning).toBe(false);
      expect(log).toContain("rest 1");
    });
  });

  it("completes a corner peek as a turn when navigation matches its side", () => {
    const { m, settle } = setup(5);
    const T = m.beginTurn(1, "peek", 0.9)!;
    expect(m.turning).toBe(false);
    m.go(1);
    expect(T.kind).toBe("anim");
    settle();
    expect(m.spread).toBe(1);
  });

  it("settles a peek of the other side, then applies the queued step", () => {
    const { m, settle } = setup(5, { start: 2 });
    const T = m.beginTurn(1, "peek", 0.9)!;
    m.go(-1);
    expect(T.pkT).toBe(0);
    settle();
    expect(m.spread).toBe(1);
  });

  describe("held peek", () => {
    it("stops asking for frames once fully open, and wakes when the hover leaves", () => {
      const { m } = setup(5);
      const T = m.beginTurn(1, "peek", 0.9)!;
      let moving = true;
      for (let i = 0; i < 100 && moving; i++) moving = m.step(0.05);
      expect(moving).toBe(false);
      expect(T.pk).toBe(1);
      expect(m.step(0.05)).toBe(false);
      T.pkT = 0;
      expect(m.step(0.05)).toBe(true);
      expect(T.pk).toBeLessThan(1);
    });

    it("keeps moving while the peek is still opening", () => {
      const { m } = setup(5);
      m.beginTurn(1, "peek", 0.9);
      expect(m.step(0.016)).toBe(true);
    });
  });

  describe("jumpPending", () => {
    it("is true from a goTo during a peek until the peek settles, and the peek stays closed", () => {
      const { m, settle } = setup(10);
      const T = m.beginTurn(1, "peek", 0.9)!;
      m.goTo(8);
      expect(m.jumpPending).toBe(true);
      expect(T.pkT).toBe(0);
      settle();
      expect(m.jumpPending).toBe(false);
      expect(m.spread).toBe(8);
    });
  });

  describe("goTo", () => {
    it("jumps next to a distant spread and turns the last step", () => {
      const { m, log, settle } = setup(10);
      m.goTo(6);
      expect(log).toContain("rest 5");
      expect(m.spread).toBe(5);
      settle();
      expect(m.spread).toBe(6);
    });

    it("turns directly to the next spread", () => {
      const { m, log, settle } = setup(10);
      m.goTo(1);
      expect(log).not.toContain("rest 0");
      settle();
      expect(m.spread).toBe(1);
    });

    it("clamps and ignores the current spread", () => {
      const { m, settle } = setup(3, { start: 1 });
      m.goTo(1);
      expect(m.turn).toBeNull();
      m.goTo(99);
      settle();
      expect(m.spread).toBe(3);
    });

    it("waits for a turn in progress, then goes", () => {
      const { m, settle } = setup(10);
      m.go(1);
      m.goTo(7);
      expect(m.spread).toBe(0);
      settle();
      expect(m.spread).toBe(7);
    });

    it("replaces queued steps", () => {
      const { m, settle } = setup(10);
      m.go(1);
      m.go(1);
      m.goTo(0);
      settle();
      expect(m.spread).toBe(0);
    });
  });

  describe("reduced motion", () => {
    it("changes spread at once with a fade and no leaf", () => {
      const { m, log } = setup(5, { reduced: true });
      m.go(1);
      expect(m.turn).toBeNull();
      expect(m.spread).toBe(1);
      expect(log).toEqual(["rest 1", "fade 0", "settled", "changed"]);
    });

    it("goTo fades straight to the spread", () => {
      const { m, log } = setup(10, { reduced: true });
      m.goTo(7);
      expect(m.spread).toBe(7);
      expect(log).toContain("fade 0");
    });

    it("is a no-op at the ends", () => {
      const { m, log } = setup(2, { reduced: true });
      m.go(-1);
      expect(log).toEqual([]);
    });
  });

  describe("setReducedMotion", () => {
    it("switches later turns to the cross-fade and back to the curl", () => {
      const { m, log, settle } = setup(5);
      m.setReducedMotion(true);
      m.go(1);
      expect(m.turn).toBeNull();
      expect(log).toContain("fade 0");
      m.setReducedMotion(false);
      m.go(1);
      expect(m.turn).not.toBeNull();
      settle();
      expect(m.spread).toBe(2);
    });

    it("settles an open peek at once when reduced motion turns on", () => {
      const { m } = setup(5);
      const T = m.beginTurn(1, "peek", 0.9)!;
      expect(T.pkT).toBe(1);
      m.setReducedMotion(true);
      expect(T.pkT).toBe(0);
    });

    it("does not touch a peek when reduced motion turns off", () => {
      const { m } = setup(5);
      m.setReducedMotion(true);
      const T = m.beginTurn(1, "peek", 0.9)!;
      m.setReducedMotion(false);
      expect(T.pkT).toBe(1);
    });

    it("never curls an open peek under reduced motion: it settles, then fades", () => {
      const { m, log, settle } = setup(5);
      const T = m.beginTurn(1, "peek", 0.9)!;
      m.setReducedMotion(true);
      m.go(1);
      expect(T.kind).toBe("peek");
      expect(T.anim).toBeNull();
      expect(m.queued).toBe(1);
      expect(m.spread).toBe(0);
      settle();
      expect(m.turn).toBeNull();
      expect(m.spread).toBe(1);
      expect(log).toContain("fade 0");
    });

    it("lets a curl already in the air finish, queueing navigation made meanwhile", () => {
      const { m, log, settle } = setup(5);
      m.go(1);
      m.setReducedMotion(true);
      m.go(1);
      expect(m.queued).toBe(1);
      expect(m.spread).toBe(0);
      settle();
      expect(m.spread).toBe(2);
      expect(log).toContain("fade 1");
    });
  });

  describe("reapply", () => {
    it("redraws the rest stacks when nothing turns", () => {
      const { m, log } = setup(5, { start: 2 });
      m.reapply();
      expect(log).toEqual(["rest 2"]);
    });

    it("redraws the turn stacks mid-turn", () => {
      const { m, log } = setup(5, { start: 2 });
      m.go(1);
      log.length = 0;
      m.reapply();
      expect(log).toEqual([`stacks ${2 + 7} ${5 - 2 - 1 + 7} 4 7`]);
    });
  });

  it("exposes the spread count and the leaf's slots", () => {
    const { m } = setup(4, { start: 1 });
    expect(m.spreads).toBe(5);
    expect(m.turnSlots()).toEqual([]);
    m.go(1);
    expect(m.turnSlots()).toEqual([3, 4]);
  });
});
