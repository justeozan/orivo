import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  DECK_STEP_PX,
  DECK_TOUCH_TILT_DEGREES,
  DECK_VISIBLE_RADIUS,
  DECK_WRAP_THRESHOLD,
  applyDeckRubberBand,
  computeDeckCardPose,
  computeDeckTouchTilt,
  createPhoneDeck,
  resolveDeckTarget,
} from "./phone-deck";

describe("computeDeckCardPose", () => {
  it("keeps the active card centred, full scale and highest in z-order", () => {
    const front = computeDeckCardPose(0, 200);
    expect(front.visible).toBe(true);
    expect(front.y).toBe(0);
    expect(front.scale).toBe(1);
    expect(front.opacity).toBe(1);
    expect(front.artOpacity).toBe(1);
    expect(front.brightness).toBe(1);
    expect(front.zIndex).toBe(1000);
    expect(front.interactive).toBe(true);
  });

  it("stacks previous cards above and next cards below symmetrically with decreasing scale", () => {
    const prev1 = computeDeckCardPose(-1, 200);
    const next1 = computeDeckCardPose(1, 200);
    const next2 = computeDeckCardPose(2, 200);

    expect(prev1.y).toBeLessThan(0);
    expect(next1.y).toBeCloseTo(-prev1.y, 4);
    expect(next2.y).toBeGreaterThan(next1.y);
    expect(next1.scale).toBeLessThan(1);
    expect(next2.scale).toBeLessThan(next1.scale);
    expect(next1.zIndex).toBeGreaterThan(next2.zIndex);
    expect(next1.brightness).toBeGreaterThan(next2.brightness);
  });

  it("keeps stacked cards opaque for backdrop-blur while softening cover art opacity", () => {
    const mid = computeDeckCardPose(0.5, 200);
    const back1 = computeDeckCardPose(1, 200);
    const back2 = computeDeckCardPose(2, 200);
    const fading = computeDeckCardPose(2.3, 200);

    // Direct vertical stack crossing without a separation detour.
    expect(mid.y).toBeCloseTo(back1.y * 0.5, 4);
    expect(back1.opacity).toBe(1);
    expect(back2.opacity).toBe(1);
    expect(back1.artOpacity).toBeLessThan(1);
    expect(back2.artOpacity).toBeLessThan(back1.artOpacity);
    expect(fading.opacity).toBeGreaterThan(0);
    expect(fading.opacity).toBeLessThan(1);
  });

  it("hides cards beyond the visible stack radius", () => {
    const far = computeDeckCardPose(DECK_VISIBLE_RADIUS + 0.1, 200);
    expect(far.visible).toBe(false);
    expect(far.opacity).toBe(0);
    expect(far.interactive).toBe(false);
  });
});

describe("computeDeckTouchTilt", () => {
  const rect = { left: 100, top: 50, width: 300, height: 180 };

  it("tilts the touched corner away into the screen and places glare under the finger", () => {
    const topRight = computeDeckTouchTilt(400, 50, rect);
    expect(topRight.tiltX).toBeCloseTo(DECK_TOUCH_TILT_DEGREES * 0.5, 4);
    expect(topRight.tiltY).toBeCloseTo(DECK_TOUCH_TILT_DEGREES * 0.5, 4);
    expect(topRight.glareX).toBe(100);
    expect(topRight.glareY).toBe(0);

    const bottomLeft = computeDeckTouchTilt(100, 230, rect);
    expect(bottomLeft.tiltX).toBeCloseTo(-DECK_TOUCH_TILT_DEGREES * 0.5, 4);
    expect(bottomLeft.tiltY).toBeCloseTo(-DECK_TOUCH_TILT_DEGREES * 0.5, 4);

    const centre = computeDeckTouchTilt(250, 140, rect);
    expect(centre.tiltX).toBe(0);
    expect(centre.tiltY).toBe(0);
  });
});

describe("applyDeckRubberBand", () => {
  it("tracks 1:1 inside the deck bounds", () => {
    expect(applyDeckRubberBand(2.4, 6)).toEqual({ position: 2.4, overscroll: 0 });
  });

  it("applies diminishing resistance past the top and bottom edges while reporting raw overscroll", () => {
    const pastEnd = applyDeckRubberBand(7, 6); // max is 5, overscroll = 2
    expect(pastEnd.overscroll).toBe(2);
    expect(pastEnd.position).toBeGreaterThan(5);
    expect(pastEnd.position).toBeLessThan(5.5);

    const pastStart = applyDeckRubberBand(-2, 6);
    expect(pastStart.overscroll).toBe(-2);
    expect(pastStart.position).toBeLessThan(0);
    expect(pastStart.position).toBeGreaterThan(-0.5);
  });
});

describe("resolveDeckTarget", () => {
  it("bounces back to the edge on a short rubber-band pull", () => {
    expect(
      resolveDeckTarget({ rawPosition: 5.8, velocityCardsPerSec: 0, count: 6, startIndex: 5 }),
    ).toEqual({ targetIndex: 5, wrapped: false });

    expect(
      resolveDeckTarget({ rawPosition: -0.9, velocityCardsPerSec: 0, count: 6, startIndex: 0 }),
    ).toEqual({ targetIndex: 0, wrapped: false });
  });

  it("wraps to the opposite end when pulled past the wrap threshold", () => {
    expect(
      resolveDeckTarget({
        rawPosition: 5 + DECK_WRAP_THRESHOLD + 0.05,
        velocityCardsPerSec: 0,
        count: 6,
        startIndex: 5,
      }),
    ).toEqual({ targetIndex: 0, wrapped: true });

    expect(
      resolveDeckTarget({
        rawPosition: -(DECK_WRAP_THRESHOLD + 0.05),
        velocityCardsPerSec: 0,
        count: 6,
        startIndex: 0,
      }),
    ).toEqual({ targetIndex: 5, wrapped: true });
  });

  it("advances one card on a gentle drag past 25% of a step", () => {
    expect(
      resolveDeckTarget({ rawPosition: 1.3, velocityCardsPerSec: 0.4, count: 6, startIndex: 1 }),
    ).toEqual({ targetIndex: 2, wrapped: false });

    expect(
      resolveDeckTarget({ rawPosition: 1.15, velocityCardsPerSec: 0.1, count: 6, startIndex: 1 }),
    ).toEqual({ targetIndex: 1, wrapped: false });
  });

  it("projects multiple cards on a fast flick and clamps to the list bounds", () => {
    const fast = resolveDeckTarget({
      rawPosition: 1.2,
      velocityCardsPerSec: 12,
      count: 20,
      startIndex: 1,
    });
    expect(fast.targetIndex).toBeGreaterThan(2);
    expect(fast.wrapped).toBe(false);

    const clamped = resolveDeckTarget({
      rawPosition: 4.5,
      velocityCardsPerSec: 15,
      count: 6,
      startIndex: 4,
    });
    expect(clamped).toEqual({ targetIndex: 5, wrapped: false });
  });
});

function pointerEvent(
  type: string,
  init: { clientX?: number; clientY: number; pointerId?: number; timeStamp?: number },
): Event {
  const event = new Event(type, { bubbles: true, cancelable: true }) as PointerEvent;
  Object.defineProperty(event, "clientX", { value: init.clientX ?? 0 });
  Object.defineProperty(event, "clientY", { value: init.clientY });
  Object.defineProperty(event, "pointerId", { value: init.pointerId ?? 1 });
  Object.defineProperty(event, "pointerType", { value: "touch" });
  Object.defineProperty(event, "button", { value: 0 });
  if (init.timeStamp !== undefined) {
    Object.defineProperty(event, "timeStamp", { value: init.timeStamp });
  }
  return event;
}

describe("createPhoneDeck controller", () => {
  let container: HTMLDivElement;
  let cards: HTMLButtonElement[];

  beforeEach(() => {
    container = document.createElement("div");
    document.body.append(container);
    cards = Array.from({ length: 5 }, (_, i) => {
      const btn = document.createElement("button");
      btn.className = "game-card";
      btn.dataset.gameId = `game-${i}`;
      container.append(btn);
      return btn;
    });
  });

  afterEach(() => {
    container.remove();
  });

  it("opens detail on tapping the front card and selects a peeking card on tap", () => {
    const onSelectIndex = vi.fn();
    const onOpenIndex = vi.fn();
    const onHaptic = vi.fn();
    const deck = createPhoneDeck({
      container,
      isActive: () => true,
      prefersReducedMotion: () => true,
      onSelectIndex,
      onOpenIndex,
      onHaptic,
    });
    deck.sync({ windowStart: 0, totalCount: 5, selectedIndex: 1 });

    // Tap the active front card (index 1) -> open detail.
    cards[1].dispatchEvent(pointerEvent("pointerdown", { clientY: 200, timeStamp: 10 }));
    cards[1].dispatchEvent(pointerEvent("pointerup", { clientY: 202, timeStamp: 40 }));
    expect(onOpenIndex).toHaveBeenCalledWith(1);
    expect(onSelectIndex).not.toHaveBeenCalled();

    // Tap the next peeking card (index 2) -> selects index 2 instead of opening detail.
    cards[2].dispatchEvent(pointerEvent("pointerdown", { clientY: 240, timeStamp: 100 }));
    cards[2].dispatchEvent(pointerEvent("pointerup", { clientY: 241, timeStamp: 130 }));
    expect(onSelectIndex).toHaveBeenCalledWith(2);
    expect(onOpenIndex).toHaveBeenCalledTimes(1);
    expect(onHaptic).toHaveBeenCalledWith("step");

    deck.destroy();
  });

  it("advances on vertical swipe without triggering open and wraps when pulled past the end", () => {
    const onSelectIndex = vi.fn();
    const onOpenIndex = vi.fn();
    const onHaptic = vi.fn();
    const deck = createPhoneDeck({
      container,
      isActive: () => true,
      prefersReducedMotion: () => true,
      onSelectIndex,
      onOpenIndex,
      onHaptic,
    });
    deck.sync({ windowStart: 0, totalCount: 5, selectedIndex: 0 });

    // Swipe up by 1 card step -> moves from 0 to 1, never opens detail.
    cards[0].dispatchEvent(pointerEvent("pointerdown", { clientY: 260, timeStamp: 10 }));
    container.dispatchEvent(pointerEvent("pointermove", { clientY: 260 - DECK_STEP_PX, timeStamp: 90 }));
    container.dispatchEvent(pointerEvent("pointerup", { clientY: 260 - DECK_STEP_PX, timeStamp: 200 }));
    expect(onSelectIndex).toHaveBeenCalledWith(1);
    expect(onOpenIndex).not.toHaveBeenCalled();

    // Move to last card (index 4), then pull past the wrap threshold -> wraps to 0.
    deck.goTo(4, true);
    onSelectIndex.mockClear();
    onHaptic.mockClear();
    const wrapPullPx = Math.ceil((DECK_WRAP_THRESHOLD + 0.2) * DECK_STEP_PX);
    cards[4].dispatchEvent(pointerEvent("pointerdown", { clientY: 300, timeStamp: 300 }));
    container.dispatchEvent(pointerEvent("pointermove", { clientY: 300 - wrapPullPx, timeStamp: 380 }));
    expect(container.dataset.deckWrap).toBe("start");
    expect(onHaptic).toHaveBeenCalledWith("wrap");
    container.dispatchEvent(pointerEvent("pointerup", { clientY: 300 - wrapPullPx, timeStamp: 500 }));
    expect(container.dataset.deckWrap).toBeUndefined();
    expect(onSelectIndex).toHaveBeenCalledWith(0);

    // Pull down past index 0 beyond the wrap threshold -> wraps cleanly to index 4.
    onSelectIndex.mockClear();
    onHaptic.mockClear();
    cards[0].dispatchEvent(pointerEvent("pointerdown", { clientY: 120, timeStamp: 600 }));
    container.dispatchEvent(pointerEvent("pointermove", { clientY: 120 + wrapPullPx, timeStamp: 680 }));
    expect(container.dataset.deckWrap).toBe("end");
    expect(onHaptic).toHaveBeenCalledWith("wrap");
    container.dispatchEvent(pointerEvent("pointerup", { clientY: 120 + wrapPullPx, timeStamp: 760 }));
    expect(container.dataset.deckWrap).toBeUndefined();
    expect(onSelectIndex).toHaveBeenCalledWith(4);

    deck.destroy();
  });

  it("strips inline deck styles cleanly when leaving phone mode", () => {
    let phone = true;
    const deck = createPhoneDeck({
      container,
      isActive: () => phone,
      prefersReducedMotion: () => true,
      onSelectIndex: vi.fn(),
      onOpenIndex: vi.fn(),
    });
    deck.sync({ windowStart: 0, totalCount: 5, selectedIndex: 1 });
    expect(cards[1].style.transform).toContain("translate3d");
    expect(cards[1].classList.contains("is-deck-front")).toBe(true);

    phone = false;
    deck.sync({ windowStart: 0, totalCount: 5, selectedIndex: 1 });
    expect(cards[1].style.transform).toBe("");
    expect(cards[1].classList.contains("is-deck-front")).toBe(false);

    deck.destroy();
  });

  it("yields clearly horizontal swipes so menu swipe navigation can take over", () => {
    const onSelectIndex = vi.fn();
    const onOpenIndex = vi.fn();
    const deck = createPhoneDeck({
      container,
      isActive: () => true,
      prefersReducedMotion: () => true,
      onSelectIndex,
      onOpenIndex,
    });
    deck.sync({ windowStart: 0, totalCount: 5, selectedIndex: 1 });

    cards[1].dispatchEvent(pointerEvent("pointerdown", { clientX: 240, clientY: 200, timeStamp: 10 }));
    container.dispatchEvent(pointerEvent("pointermove", { clientX: 140, clientY: 206, timeStamp: 60 }));
    container.dispatchEvent(pointerEvent("pointerup", { clientX: 140, clientY: 206, timeStamp: 80 }));

    expect(onSelectIndex).not.toHaveBeenCalled();
    expect(onOpenIndex).not.toHaveBeenCalled();
    deck.destroy();
  });
});
