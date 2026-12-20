/**
 * Vertical stacked card deck for phones in landscape (`html[data-device="phone"]`).
 *
 * Reuses the existing `#game-cards` DOM rather than mounting a second list:
 * pure pose/momentum/tilt math lives at the top (tested in `phone-deck.test.ts`),
 * and the controller below drives `transform`/`opacity`/`z-index` directly on
 * the few cards within sight so 120 Hz drags never trigger layout.
 */

export const DECK_VISIBLE_RADIUS = 2.6;
export const DECK_STEP_PX = 72;
export const DECK_TAP_SLOP_PX = 8;
/** Pull distance (in card steps) past an edge before releasing wraps to the other end. */
export const DECK_WRAP_THRESHOLD = 1.45;
/** Max 3D tilt (degrees) when a finger rests on a card. */
export const DECK_TOUCH_TILT_DEGREES = 11;

export interface DeckCardPose {
  visible: boolean;
  /** Offset from the deck centre in pixels. */
  y: number;
  scale: number;
  /** Opacity of the whole card (stays 1 within ±2 so backdrop-filter blurs cards behind). */
  opacity: number;
  /** Opacity of the cover artwork over the card's frosted-blur backing (0..1). */
  artOpacity: number;
  /** Dimming multiplier for cards behind the front one (0..1). */
  brightness: number;
  zIndex: number;
  /** Subtle vertical parallax for the cover art inside the card, in pixels. */
  artY: number;
  /** Whether this card is close enough to receive taps. */
  interactive: boolean;
}

export interface TouchTiltSample {
  tiltX: number;
  tiltY: number;
  glareX: number;
  glareY: number;
}

/**
 * Compute 3D press tilt and specular glare from a touch point inside a card box.
 * Pressing near an edge pushes that edge away into the screen, matching desktop hover.
 */
export function computeDeckTouchTilt(
  clientX: number,
  clientY: number,
  rect: { left: number; top: number; width: number; height: number },
): TouchTiltSample {
  if (rect.width <= 0 || rect.height <= 0) {
    return { tiltX: 0, tiltY: 0, glareX: 50, glareY: 50 };
  }
  const nx = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
  const ny = Math.min(1, Math.max(0, (clientY - rect.top) / rect.height));
  return {
    tiltX: (0.5 - ny) * DECK_TOUCH_TILT_DEGREES,
    tiltY: (nx - 0.5) * DECK_TOUCH_TILT_DEGREES,
    glareX: nx * 100,
    glareY: ny * 100,
  };
}

/**
 * Pure geometry for one card at a continuous `offset = cardIndex - deckPosition`.
 *
 * Positive offsets sit below the front card (next games), negative offsets
 * above (previous games). The card itself stays opaque through ±2 so its
 * `backdrop-filter` blurs every card stacked behind it while the cover art
 * turns subtly translucent via `artOpacity`, keeping the artwork crisp.
 */
export function computeDeckCardPose(offset: number, cardHeight: number): DeckCardPose {
  const abs = Math.abs(offset);
  if (abs > DECK_VISIBLE_RADIUS) {
    return {
      visible: false,
      y: 0,
      scale: 0.72,
      opacity: 0,
      artOpacity: 0.45,
      brightness: 0.4,
      zIndex: 0,
      artY: 0,
      interactive: false,
    };
  }

  const sign = offset < 0 ? -1 : offset > 0 ? 1 : 0;
  // Tight stacked shelves: slot ±1 peeks ~16px past the front edge after scaling,
  // slot ±2 peeks another ~12px behind it.
  const yFactor = abs <= 1 ? abs * 0.165 : 0.165 + (abs - 1) * 0.12;
  const y = sign * yFactor * cardHeight;

  const scale = abs <= 1 ? 1 - abs * 0.14 : Math.max(0.68, 0.86 - (abs - 1) * 0.1);
  const brightness = Math.max(0.42, 1 - abs * 0.27);
  // Keep card opacity at 1 while another card can sit behind it so CSS
  // `backdrop-filter` blurs the stack underneath instead of double-exposing it;
  // fade the whole card smoothly past ±2 where only the wallpaper remains.
  const opacity =
    abs <= 2 ? 1 : Math.max(0, 1 - (abs - 2) / (DECK_VISIBLE_RADIUS - 2));
  const artOpacity =
    abs <= 1
      ? 1 - abs * 0.12
      : abs <= 2
        ? 0.88 - (abs - 1) * 0.22
        : Math.max(0.45, 0.66 - (abs - 2) * 0.35);

  const zIndex = Math.max(1, 1000 - Math.round(abs * 400));
  const artY = Math.max(-7, Math.min(7, -offset * 4.5));

  return {
    visible: true,
    y,
    scale,
    opacity,
    artOpacity,
    brightness,
    zIndex,
    artY,
    interactive: abs <= 2.1,
  };
}

/**
 * Elastic resistance past either end of the deck.
 *
 * Inside `[0, count - 1]` tracking is 1:1; beyond the boundary the visual
 * displacement compresses smoothly while the raw overscroll keeps counting so
 * a sustained pull can still cross `DECK_WRAP_THRESHOLD` and loop around.
 */
export function applyDeckRubberBand(rawPosition: number, count: number): {
  position: number;
  overscroll: number;
} {
  if (count <= 1) {
    const damped = (rawPosition * 0.22) / (1 + Math.abs(rawPosition) * 0.8);
    return { position: damped, overscroll: 0 };
  }
  const max = count - 1;
  if (rawPosition < 0) {
    const overscroll = rawPosition;
    const mag = Math.abs(overscroll);
    const damped = -((mag * 0.34) / (1 + mag * 0.65));
    return { position: damped, overscroll };
  }
  if (rawPosition > max) {
    const overscroll = rawPosition - max;
    const damped = max + (overscroll * 0.34) / (1 + overscroll * 0.65);
    return { position: damped, overscroll };
  }
  return { position: rawPosition, overscroll: 0 };
}

/**
 * Decide which index the deck settles onto when the finger lifts.
 *
 * - A deliberate pull past `DECK_WRAP_THRESHOLD` at either end loops to the
 *   opposite end (`count - 1 -> 0` or `0 -> count - 1`).
 * - A shorter pull past an edge bounces back to that edge (rubber-band).
 * - Inside the list, velocity projects forward up to 5 cards for fast flicks,
 *   while a slow drag commits once past 25% of a step.
 */
export function resolveDeckTarget(options: {
  rawPosition: number;
  velocityCardsPerSec: number;
  count: number;
  startIndex: number;
}): { targetIndex: number; wrapped: boolean } {
  const { rawPosition, velocityCardsPerSec, count, startIndex } = options;
  if (count <= 1) return { targetIndex: 0, wrapped: false };

  const max = count - 1;
  if (rawPosition > max) {
    if (rawPosition - max >= DECK_WRAP_THRESHOLD) {
      return { targetIndex: 0, wrapped: true };
    }
    return { targetIndex: max, wrapped: false };
  }
  if (rawPosition < 0) {
    if (-rawPosition >= DECK_WRAP_THRESHOLD) {
      return { targetIndex: max, wrapped: true };
    }
    return { targetIndex: 0, wrapped: false };
  }

  const clampedStart = Math.max(0, Math.min(max, startIndex));
  const delta = rawPosition - clampedStart;

  // Fast flick: project by momentum, bounded so a single swipe never feels wild.
  if (Math.abs(velocityCardsPerSec) >= 2.2) {
    const momentum = Math.sign(velocityCardsPerSec) * Math.min(5, Math.max(1, Math.round(Math.abs(velocityCardsPerSec) * 0.24)));
    const projected = Math.round(rawPosition + momentum * 0.65);
    // Guarantee a flick always moves at least one card in its direction.
    const stepped =
      projected === clampedStart ? clampedStart + Math.sign(velocityCardsPerSec) : projected;
    return { targetIndex: Math.max(0, Math.min(max, stepped)), wrapped: false };
  }

  // Slow drag: commit once past a quarter-card so thumb flicks feel responsive.
  if (Math.abs(delta) >= 0.25 && Math.abs(delta) < 0.5) {
    const nudged = clampedStart + Math.sign(delta);
    return { targetIndex: Math.max(0, Math.min(max, nudged)), wrapped: false };
  }

  return { targetIndex: Math.max(0, Math.min(max, Math.round(rawPosition))), wrapped: false };
}

export interface PhoneDeckOptions {
  container: HTMLElement;
  isActive: () => boolean;
  prefersReducedMotion: () => boolean;
  onSelectIndex: (index: number) => void;
  onOpenIndex: (index: number) => void;
  onHaptic?: (kind: "step" | "wrap") => void;
}

export interface PhoneDeckController {
  /** Re-apply poses after cards are rendered or the window/selection changes. */
  sync: (state: { windowStart: number; totalCount: number; selectedIndex: number }) => void;
  /** Animate (or jump under reduced motion) to a new selection from outside (pad, browse bar). */
  goTo: (index: number, instant?: boolean) => void;
  /** True while the phone deck owns tap/drag events on `#game-cards`. */
  handlesPointer: () => boolean;
  destroy: () => void;
}

const SPRING_STIFFNESS = 300;
const SPRING_DAMPING = 32;
const TILT_SMOOTHING_HZ = 22;

function defaultHaptic(kind: "step" | "wrap"): void {
  if (typeof navigator !== "undefined" && typeof navigator.vibrate === "function") {
    try {
      navigator.vibrate(kind === "wrap" ? 12 : 5);
    } catch {
      // Ignored on platforms that block vibration without prior gesture.
    }
  }
}

export function createPhoneDeck(options: PhoneDeckOptions): PhoneDeckController {
  const { container, isActive, prefersReducedMotion, onSelectIndex, onOpenIndex } = options;
  const triggerHaptic = options.onHaptic ?? defaultHaptic;

  let windowStart = 0;
  let totalCount = 0;
  let position = 0;
  let target = 0;
  let velocity = 0;
  let announcedIndex = 0;
  let rafId = 0;
  let lastFrameMs = 0;
  let activeStylesApplied = false;

  // Pointer drag state.
  let pointerId: number | null = null;
  let dragStartX = 0;
  let dragStartY = 0;
  let dragStartPos = 0;
  let dragStartIndex = 0;
  let rawDragPosition = 0;
  let dragged = false;
  let lastMoveY = 0;
  let lastMoveMs = 0;
  let dragVelocity = 0;
  let wrapSignalled = false;
  let pressedCardIndex: number | null = null;

  // Tactile 3D press tilt state.
  let tiltedCardIndex: number | null = null;
  let tiltCardRect: { left: number; top: number; width: number; height: number } | null = null;
  let tiltX = 0;
  let tiltY = 0;
  let tiltTargetX = 0;
  let tiltTargetY = 0;
  let pressScale = 1;
  let pressScaleTarget = 1;
  let glareX = 50;
  let glareY = 50;
  let tiltActive = false;

  const stopLoop = (): void => {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
    lastFrameMs = 0;
  };

  const resetTiltInstant = (): void => {
    tiltedCardIndex = null;
    tiltCardRect = null;
    tiltX = 0;
    tiltY = 0;
    tiltTargetX = 0;
    tiltTargetY = 0;
    pressScale = 1;
    pressScaleTarget = 1;
    tiltActive = false;
  };

  const releaseTilt = (): void => {
    tiltTargetX = 0;
    tiltTargetY = 0;
    pressScaleTarget = 1;
    tiltActive = false;
    tiltCardRect = null;
  };

  const clearCardStyles = (): void => {
    if (!activeStylesApplied) return;
    activeStylesApplied = false;
    resetTiltInstant();
    delete container.dataset.deckWrap;
    for (const card of container.querySelectorAll<HTMLElement>(".game-card")) {
      card.style.removeProperty("transform");
      card.style.removeProperty("opacity");
      card.style.removeProperty("z-index");
      card.style.removeProperty("visibility");
      card.style.removeProperty("pointer-events");
      card.style.removeProperty("--deck-brightness");
      card.style.removeProperty("--deck-art-opacity");
      card.style.removeProperty("--deck-art-y");
      card.classList.remove("is-deck-front", "is-tilting");
    }
  };

  const measuredCardHeight = (): number => {
    const first = container.querySelector<HTMLElement>(".game-card");
    const h = first?.offsetHeight ?? 0;
    return h > 40 ? h : 188;
  };

  const paint = (): void => {
    if (!isActive()) {
      clearCardStyles();
      return;
    }
    activeStylesApplied = true;
    const cardHeight = measuredCardHeight();
    const cards = container.querySelectorAll<HTMLElement>(".game-card");
    const frontIndex = Math.round(position);

    cards.forEach((card, localIndex) => {
      const globalIndex = windowStart + localIndex;
      const offset = globalIndex - position;
      const pose = computeDeckCardPose(offset, cardHeight);

      if (!pose.visible) {
        card.style.visibility = "hidden";
        card.style.pointerEvents = "none";
        card.style.opacity = "0";
        card.classList.remove("is-deck-front", "is-tilting");
        return;
      }

      const isTiltedCard = tiltedCardIndex === globalIndex;
      const rx = isTiltedCard ? tiltX : 0;
      const ry = isTiltedCard ? tiltY : 0;
      const combinedScale = pose.scale * (isTiltedCard ? pressScale : 1);

      card.style.visibility = "visible";
      card.style.pointerEvents = pose.interactive ? "auto" : "none";
      const has3d = Math.abs(rx) > 0.04 || Math.abs(ry) > 0.04;
      card.style.transform = has3d
        ? `perspective(900px) translate3d(0, ${pose.y.toFixed(2)}px, 0) rotateX(${rx.toFixed(2)}deg) rotateY(${ry.toFixed(2)}deg) scale(${combinedScale.toFixed(4)})`
        : `translate3d(0, ${pose.y.toFixed(2)}px, 0) scale(${combinedScale.toFixed(4)})`;
      card.style.opacity = pose.opacity.toFixed(3);
      card.style.zIndex = String(pose.zIndex);
      card.style.setProperty("--deck-brightness", pose.brightness.toFixed(3));
      card.style.setProperty("--deck-art-opacity", pose.artOpacity.toFixed(3));
      card.style.setProperty("--deck-art-y", `${pose.artY.toFixed(2)}px`);
      if (isTiltedCard && tiltActive) {
        card.style.setProperty("--glare-x", `${glareX.toFixed(1)}%`);
        card.style.setProperty("--glare-y", `${glareY.toFixed(1)}%`);
      }
      card.classList.toggle("is-tilting", isTiltedCard && tiltActive);
      card.classList.toggle("is-deck-front", globalIndex === frontIndex && Math.abs(offset) < 0.35);
    });
  };

  const announceIfCrossed = (): void => {
    if (totalCount === 0) return;
    const nearest = Math.max(0, Math.min(totalCount - 1, Math.round(position)));
    if (nearest !== announcedIndex) {
      announcedIndex = nearest;
      triggerHaptic("step");
      onSelectIndex(nearest);
    }
  };

  const tick = (nowMs: number): void => {
    rafId = 0;
    if (!isActive()) return;

    const dt = lastFrameMs > 0 ? Math.min(0.032, Math.max(0.001, (nowMs - lastFrameMs) / 1000)) : 1 / 60;
    lastFrameMs = nowMs;

    let positionSettled = true;
    if (pointerId === null) {
      // Two sub-steps keep spring integration rock-solid across 60 Hz and 120 Hz displays.
      const halfDt = dt / 2;
      for (let s = 0; s < 2; s++) {
        const force = (target - position) * SPRING_STIFFNESS - velocity * SPRING_DAMPING;
        velocity += force * halfDt;
        position += velocity * halfDt;
      }
      announceIfCrossed();
      if (Math.abs(target - position) < 0.0015 && Math.abs(velocity) < 0.006) {
        position = target;
        velocity = 0;
      } else {
        positionSettled = false;
      }
    }

    // Exponentially smooth tactile 3D tilt & press depression.
    const alpha = 1 - Math.exp(-TILT_SMOOTHING_HZ * dt);
    tiltX += (tiltTargetX - tiltX) * alpha;
    tiltY += (tiltTargetY - tiltY) * alpha;
    pressScale += (pressScaleTarget - pressScale) * alpha;

    const tiltSettled =
      Math.abs(tiltTargetX - tiltX) < 0.04 &&
      Math.abs(tiltTargetY - tiltY) < 0.04 &&
      Math.abs(pressScaleTarget - pressScale) < 0.0008;

    if (tiltSettled) {
      tiltX = tiltTargetX;
      tiltY = tiltTargetY;
      pressScale = pressScaleTarget;
      if (!tiltActive && tiltTargetX === 0 && tiltTargetY === 0) {
        tiltedCardIndex = null;
      }
    }

    paint();
    if (!positionSettled || !tiltSettled) {
      rafId = requestAnimationFrame(tick);
    }
  };

  const startLoop = (): void => {
    if (prefersReducedMotion()) {
      stopLoop();
      position = target;
      velocity = 0;
      resetTiltInstant();
      paint();
      return;
    }
    if (!rafId) {
      lastFrameMs = 0;
      rafId = requestAnimationFrame(tick);
    }
  };

  const cardFromTarget = (
    eventTarget: EventTarget | null,
  ): { index: number; element: HTMLElement } | null => {
    const el = eventTarget instanceof Element ? eventTarget.closest<HTMLElement>(".game-card") : null;
    if (!el || !container.contains(el)) return null;
    const cards = Array.from(container.querySelectorAll<HTMLElement>(".game-card"));
    const local = cards.indexOf(el);
    return local >= 0 ? { index: windowStart + local, element: el } : null;
  };

  const updateTouchTiltFromPointer = (clientX: number, clientY: number): void => {
    if (!tiltCardRect || prefersReducedMotion()) return;
    const sample = computeDeckTouchTilt(clientX, clientY, tiltCardRect);
    tiltTargetX = sample.tiltX;
    tiltTargetY = sample.tiltY;
    glareX = sample.glareX;
    glareY = sample.glareY;
    pressScaleTarget = 0.984;
    tiltActive = true;
    startLoop();
  };

  const onPointerDown = (event: PointerEvent): void => {
    if (!isActive() || totalCount === 0) return;
    if (event.pointerType === "mouse" && event.button !== 0) return;

    stopLoop();
    pointerId = event.pointerId;
    dragStartX = event.clientX ?? 0;
    dragStartY = event.clientY;
    dragStartPos = position;
    dragStartIndex = Math.max(0, Math.min(totalCount - 1, Math.round(position)));
    rawDragPosition = position;
    dragged = false;
    lastMoveY = event.clientY;
    lastMoveMs = event.timeStamp;
    dragVelocity = 0;
    wrapSignalled = false;

    const hit = cardFromTarget(event.target);
    pressedCardIndex = hit?.index ?? null;
    if (hit && !prefersReducedMotion()) {
      tiltedCardIndex = hit.index;
      const box = hit.element.getBoundingClientRect();
      tiltCardRect = box.width > 0 && box.height > 0 ? box : null;
      updateTouchTiltFromPointer(event.clientX ?? 0, event.clientY);
    } else {
      releaseTilt();
    }
  };

  const onPointerMove = (event: PointerEvent): void => {
    if (pointerId === null || event.pointerId !== pointerId) return;

    const deltaX = (event.clientX ?? 0) - dragStartX;
    const deltaY = event.clientY - dragStartY;
    if (!dragged) {
      if (Math.hypot(deltaX, deltaY) < DECK_TAP_SLOP_PX) {
        updateTouchTiltFromPointer(event.clientX ?? 0, event.clientY);
        return;
      }
      // Yield clearly horizontal swipes to top-level menu swipe navigation.
      if (Math.abs(deltaX) > Math.abs(deltaY) * 1.2) {
        pointerId = null;
        pressedCardIndex = null;
        releaseTilt();
        startLoop();
        return;
      }
      dragged = true;
      releaseTilt();
      try {
        container.setPointerCapture(event.pointerId);
      } catch {
        // Synthetic pointer events in tests may not have an active pointer id.
      }
    }

    // Swiping up (negative deltaY) advances forward into the deck (higher index).
    rawDragPosition = dragStartPos - deltaY / DECK_STEP_PX;

    const dtMs = Math.max(1, event.timeStamp - lastMoveMs);
    const instantVel = -((event.clientY - lastMoveY) / DECK_STEP_PX) / (dtMs / 1000);
    dragVelocity = dragVelocity * 0.55 + instantVel * 0.45;
    lastMoveY = event.clientY;
    lastMoveMs = event.timeStamp;

    const { position: bounded, overscroll } = applyDeckRubberBand(rawDragPosition, totalCount);
    position = bounded;

    const wrapReady = totalCount > 1 && Math.abs(overscroll) >= DECK_WRAP_THRESHOLD;
    if (wrapReady && !wrapSignalled) {
      wrapSignalled = true;
      container.dataset.deckWrap = overscroll > 0 ? "start" : "end";
      triggerHaptic("wrap");
    } else if (!wrapReady && wrapSignalled) {
      wrapSignalled = false;
      delete container.dataset.deckWrap;
    }

    announceIfCrossed();
    paint();
    if (Math.abs(tiltX) > 0.04 || Math.abs(tiltY) > 0.04 || Math.abs(pressScale - 1) > 0.001) {
      startLoop();
    }
  };

  const finishDrag = (event: PointerEvent, cancelled: boolean): void => {
    if (pointerId === null || event.pointerId !== pointerId) return;
    pointerId = null;
    delete container.dataset.deckWrap;
    releaseTilt();

    try {
      if (container.hasPointerCapture(event.pointerId)) {
        container.releasePointerCapture(event.pointerId);
      }
    } catch {
      // Ignored when capture was never taken.
    }

    if (cancelled) {
      target = Math.max(0, Math.min(Math.max(0, totalCount - 1), announcedIndex));
      velocity = 0;
      startLoop();
      return;
    }

    if (!dragged) {
      const tapped = pressedCardIndex;
      pressedCardIndex = null;
      if (tapped === null || totalCount === 0) {
        startLoop();
        return;
      }
      if (tapped === announcedIndex) {
        resetTiltInstant();
        paint();
        onOpenIndex(tapped);
      } else {
        target = Math.max(0, Math.min(totalCount - 1, tapped));
        announcedIndex = target;
        velocity = 0;
        triggerHaptic("step");
        onSelectIndex(target);
        startLoop();
      }
      return;
    }

    // Stale velocity check: if the finger paused before lifting, drop flick inertia.
    const pauseMs = event.timeStamp - lastMoveMs;
    const effectiveVel = pauseMs > 90 ? 0 : dragVelocity;

    const { targetIndex, wrapped } = resolveDeckTarget({
      rawPosition: rawDragPosition,
      velocityCardsPerSec: effectiveVel,
      count: totalCount,
      startIndex: dragStartIndex,
    });

    target = targetIndex;
    if (wrapped) {
      // Bring the wrapped card in smoothly from just outside the opposite side.
      position = targetIndex === 0 ? -0.55 : totalCount - 1 + 0.55;
      velocity = 0;
      announcedIndex = targetIndex;
      onSelectIndex(targetIndex);
      startLoop();
      return;
    }

    velocity = Math.max(-14, Math.min(14, effectiveVel * 0.45));
    if (targetIndex !== announcedIndex) {
      announcedIndex = targetIndex;
      triggerHaptic("step");
      onSelectIndex(targetIndex);
    }
    startLoop();
  };

  const onPointerUp = (event: PointerEvent): void => finishDrag(event, false);
  const onPointerCancel = (event: PointerEvent): void => finishDrag(event, true);

  container.addEventListener("pointerdown", onPointerDown);
  container.addEventListener("pointermove", onPointerMove);
  container.addEventListener("pointerup", onPointerUp);
  container.addEventListener("pointercancel", onPointerCancel);

  return {
    sync({ windowStart: nextStart, totalCount: nextCount, selectedIndex }) {
      windowStart = nextStart;
      totalCount = nextCount;
      const clamped = nextCount > 0 ? Math.max(0, Math.min(nextCount - 1, selectedIndex)) : 0;

      if (!isActive()) {
        stopLoop();
        position = clamped;
        target = clamped;
        announcedIndex = clamped;
        clearCardStyles();
        return;
      }

      // Only snap/retarget when the user is not mid-drag and the list changed out
      // from under the current position (e.g. initial load, segment switch, sort).
      if (pointerId === null) {
        if (!activeStylesApplied || nextCount <= 1 || target > nextCount - 1) {
          stopLoop();
          position = clamped;
          target = clamped;
          velocity = 0;
          announcedIndex = clamped;
        } else if (clamped !== target && clamped !== announcedIndex) {
          target = clamped;
          announcedIndex = clamped;
          startLoop();
        }
      }
      paint();
    },

    goTo(index, instant = false) {
      if (totalCount === 0) return;
      const clamped = Math.max(0, Math.min(totalCount - 1, index));
      target = clamped;
      announcedIndex = clamped;
      if (!isActive()) {
        stopLoop();
        position = clamped;
        velocity = 0;
        clearCardStyles();
        return;
      }
      if (instant || prefersReducedMotion() || Math.abs(clamped - position) > 6) {
        // Large jumps (e.g. wrapping on a big library via gamepad) step in smoothly
        // from half a card away rather than flying across 80 cards.
        if (!instant && !prefersReducedMotion() && Math.abs(clamped - position) > 6) {
          position = clamped === 0 ? -0.45 : clamped + 0.45;
          velocity = 0;
          startLoop();
        } else {
          stopLoop();
          position = clamped;
          velocity = 0;
          paint();
        }
        return;
      }
      startLoop();
    },

    handlesPointer: () => isActive(),

    destroy() {
      stopLoop();
      clearCardStyles();
      container.removeEventListener("pointerdown", onPointerDown);
      container.removeEventListener("pointermove", onPointerMove);
      container.removeEventListener("pointerup", onPointerUp);
      container.removeEventListener("pointercancel", onPointerCancel);
    },
  };
}
