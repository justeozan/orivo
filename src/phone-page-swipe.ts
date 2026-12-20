/**
 * Horizontal touch-swipe navigation between top-level phone menus
 * (`Library` ↔ `Store` ↔ `[Me]` ↔ `Settings`).
 *
 * Pure gesture resolution lives at the top (tested in `phone-page-swipe.test.ts`).
 * While dragging horizontally, both the active page and the adjacent page ride
 * linked 1:1 GPU transforms (`translate3d`) and settle via a 120 Hz critically
 * damped spring carrying the finger's release velocity — zero black gap, zero
 * forced reflow, and zero jump on release.
 */

export const PAGE_SWIPE_SLOP_PX = 14;
export const PAGE_SWIPE_COMMIT_PX = 60;
export const PAGE_SWIPE_FLICK_MIN_PX = 26;
export const PAGE_SWIPE_FLICK_VELOCITY = 420;
/** Horizontal motion must beat vertical motion by this factor to lock the swipe. */
export const PAGE_SWIPE_AXIS_RATIO = 1.35;

export interface PageSwipeResult {
  nextPage: string | null;
  /** `+1` moved to the next tab (swiped left), `-1` moved to the previous tab (swiped right). */
  direction: -1 | 0 | 1;
}

export function resolvePhonePageSwipe(options: {
  pages: readonly string[];
  currentPage: string;
  deltaX: number;
  velocityPxPerSec: number;
}): PageSwipeResult {
  const { pages, currentPage, deltaX, velocityPxPerSec } = options;
  const index = pages.indexOf(currentPage);
  if (index < 0 || pages.length <= 1) return { nextPage: null, direction: 0 };

  const absX = Math.abs(deltaX);
  const absVel = Math.abs(velocityPxPerSec);
  const fastFlick =
    absX >= PAGE_SWIPE_FLICK_MIN_PX &&
    absVel >= PAGE_SWIPE_FLICK_VELOCITY &&
    Math.sign(velocityPxPerSec) === Math.sign(deltaX);

  if (absX < PAGE_SWIPE_COMMIT_PX && !fastFlick) {
    return { nextPage: null, direction: 0 };
  }

  // Swiping left (negative deltaX) advances to the next tab to the right.
  const direction: -1 | 1 = deltaX < 0 ? 1 : -1;
  const targetIndex = index + direction;
  if (targetIndex < 0 || targetIndex >= pages.length) {
    return { nextPage: null, direction: 0 };
  }

  return { nextPage: pages[targetIndex], direction };
}

export interface PhonePageSwipeOptions {
  root: HTMLElement;
  isActive: () => boolean;
  isBlocked: () => boolean;
  prefersReducedMotion: () => boolean;
  getPages: () => readonly string[];
  getCurrentPage: () => string;
  getActivePageElement: () => HTMLElement | null;
  /** Returns the container element for any top-level menu so it can slide in live. */
  getPageElement?: (page: string) => HTMLElement | null;
  /** Optional warm-up hook called as soon as a neighbor page is revealed during drag. */
  onPreparePage?: (page: string) => void;
  onNavigate: (page: string) => void;
  onHaptic?: () => void;
}

export interface PhonePageSwipeController {
  destroy: () => void;
}

const IGNORED_ORIGIN_SELECTOR =
  "input, textarea, select, [contenteditable], .topbar, .library-source-menu, .notifications-panel, .play-launch-menu";

// Critically damped spring for snappy, overshoot-free page settlement (~200ms).
const SWIPE_SPRING_STIFFNESS = 360;
const SWIPE_SPRING_DAMPING = 38;

function defaultSwipeHaptic(): void {
  if (typeof navigator !== "undefined" && typeof navigator.vibrate === "function") {
    try {
      navigator.vibrate(6);
    } catch {
      // Ignored on platforms blocking vibration.
    }
  }
}

/**
 * True when an ancestor between `origin` and `root` is horizontally scrollable
 * and still has room to scroll in the finger's movement direction.
 */
function hasHorizontalScrollerInDirection(
  origin: Element | null,
  root: HTMLElement,
  deltaX: number,
): boolean {
  let node = origin;
  while (node && node !== root) {
    if (node instanceof HTMLElement && node.scrollWidth > node.clientWidth + 2) {
      const style = typeof getComputedStyle === "function" ? getComputedStyle(node) : null;
      const overflowX = style?.overflowX ?? "";
      if (overflowX === "auto" || overflowX === "scroll") {
        const maxScroll = node.scrollWidth - node.clientWidth;
        if (deltaX < 0 && node.scrollLeft < maxScroll - 2) return true;
        if (deltaX > 0 && node.scrollLeft > 2) return true;
      }
    }
    node = node.parentElement;
  }
  return false;
}

function clearSwipeStyles(el: HTMLElement | null): void {
  if (!el) return;
  delete el.dataset.swipeLayer;
  el.style.removeProperty("transform");
}

export function createPhonePageSwipe(options: PhonePageSwipeOptions): PhonePageSwipeController {
  const {
    root,
    isActive,
    isBlocked,
    prefersReducedMotion,
    getPages,
    getCurrentPage,
    getActivePageElement,
    getPageElement,
    onPreparePage,
    onNavigate,
  } = options;
  const triggerHaptic = options.onHaptic ?? defaultSwipeHaptic;

  let pointerId: number | null = null;
  let startX = 0;
  let startY = 0;
  let lastX = 0;
  let lastMs = 0;
  let velocityX = 0;
  let originElement: Element | null = null;
  let axis: "pending" | "horizontal" | "rejected" = "pending";

  // Active dual-page drag & spring settlement state.
  let viewportWidth = 914;
  let currentEl: HTMLElement | null = null;
  let neighborEl: HTMLElement | null = null;
  let neighborDir: -1 | 0 | 1 = 0;
  let visualOffset = 0;

  let rafId = 0;
  let lastFrameMs = 0;
  let springTarget = 0;
  let springVel = 0;
  let settlingCurrent: HTMLElement | null = null;
  let settlingNeighbor: HTMLElement | null = null;
  let settlingNeighborDir: -1 | 0 | 1 = 0;

  const stopSpring = (): void => {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
    lastFrameMs = 0;
    clearSwipeStyles(settlingCurrent);
    clearSwipeStyles(settlingNeighbor);
    settlingCurrent = null;
    settlingNeighbor = null;
    settlingNeighborDir = 0;
  };

  const applyDualTransforms = (
    primary: HTMLElement | null,
    secondary: HTMLElement | null,
    dir: -1 | 0 | 1,
    offsetPx: number,
  ): void => {
    if (primary) {
      primary.style.transform = `translate3d(${offsetPx.toFixed(1)}px, 0, 0)`;
    }
    if (secondary && dir !== 0) {
      const secondaryOffset = offsetPx + dir * viewportWidth;
      secondary.style.transform = `translate3d(${secondaryOffset.toFixed(1)}px, 0, 0)`;
    }
  };

  const setPreviewNeighbor = (dir: -1 | 0 | 1): void => {
    if (dir === neighborDir) return;
    clearSwipeStyles(neighborEl);
    neighborEl = null;
    neighborDir = 0;
    if (dir === 0 || !getPageElement) return;

    const pages = getPages();
    const idx = pages.indexOf(getCurrentPage());
    const targetIndex = idx + dir;
    if (idx < 0 || targetIndex < 0 || targetIndex >= pages.length) return;

    const targetPage = pages[targetIndex];
    onPreparePage?.(targetPage);
    const el = getPageElement(targetPage);
    if (!el || el === currentEl) return;

    neighborEl = el;
    neighborDir = dir;
    neighborEl.dataset.swipeLayer = "preview";
  };

  const tickSpring = (nowMs: number): void => {
    rafId = 0;
    const dt = lastFrameMs > 0 ? Math.min(0.032, Math.max(0.001, (nowMs - lastFrameMs) / 1000)) : 1 / 60;
    lastFrameMs = nowMs;

    const halfDt = dt / 2;
    for (let s = 0; s < 2; s++) {
      const force = (springTarget - visualOffset) * SWIPE_SPRING_STIFFNESS - springVel * SWIPE_SPRING_DAMPING;
      springVel += force * halfDt;
      visualOffset += springVel * halfDt;
    }

    if (Math.abs(springTarget - visualOffset) < 0.75 && Math.abs(springVel) < 12) {
      visualOffset = springTarget;
      stopSpring();
      return;
    }

    applyDualTransforms(settlingCurrent, settlingNeighbor, settlingNeighborDir, visualOffset);
    rafId = requestAnimationFrame(tickSpring);
  };

  const startSettleSpring = (
    primary: HTMLElement | null,
    secondary: HTMLElement | null,
    dir: -1 | 0 | 1,
    targetPx: number,
    initialVelPx: number,
  ): void => {
    stopSpring();
    if (!primary || prefersReducedMotion()) {
      clearSwipeStyles(primary);
      clearSwipeStyles(secondary);
      return;
    }
    settlingCurrent = primary;
    settlingNeighbor = secondary;
    settlingNeighborDir = dir;
    springTarget = targetPx;
    springVel = Math.max(-4200, Math.min(4200, initialVelPx));
    lastFrameMs = 0;
    applyDualTransforms(settlingCurrent, settlingNeighbor, settlingNeighborDir, visualOffset);
    rafId = requestAnimationFrame(tickSpring);
  };

  const onPointerDown = (event: PointerEvent): void => {
    if (!isActive() || isBlocked()) return;
    if (event.pointerType === "mouse" && event.button !== 0) return;

    const currentPage = getCurrentPage();
    const pages = getPages();
    if (!pages.includes(currentPage) || pages.length <= 1) return;

    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest(IGNORED_ORIGIN_SELECTOR)) return;

    // Finish any prior transition immediately so rapid back-to-back swipes never collide.
    stopSpring();
    clearSwipeStyles(currentEl);
    clearSwipeStyles(neighborEl);
    currentEl = null;
    neighborEl = null;
    neighborDir = 0;
    visualOffset = 0;

    pointerId = event.pointerId;
    startX = event.clientX;
    startY = event.clientY;
    lastX = event.clientX;
    lastMs = event.timeStamp;
    velocityX = 0;
    originElement = target;
    axis = "pending";
  };

  const onPointerMove = (event: PointerEvent): void => {
    if (pointerId === null || event.pointerId !== pointerId || axis === "rejected") return;

    const dx = event.clientX - startX;
    const dy = event.clientY - startY;

    if (axis === "pending") {
      if (Math.hypot(dx, dy) < PAGE_SWIPE_SLOP_PX) return;
      if (
        Math.abs(dx) <= Math.abs(dy) * PAGE_SWIPE_AXIS_RATIO ||
        hasHorizontalScrollerInDirection(originElement, root, dx)
      ) {
        axis = "rejected";
        return;
      }
      axis = "horizontal";
      viewportWidth = Math.max(
        320,
        root.clientWidth || (typeof window !== "undefined" ? window.innerWidth : 914),
      );
      currentEl = getActivePageElement();
      if (currentEl && !prefersReducedMotion()) {
        currentEl.dataset.swipeLayer = "active";
      }
    }

    const dtMs = Math.max(1, event.timeStamp - lastMs);
    const instantVel = ((event.clientX - lastX) / dtMs) * 1000;
    velocityX = velocityX * 0.55 + instantVel * 0.45;
    lastX = event.clientX;
    lastMs = event.timeStamp;

    if (!currentEl || prefersReducedMotion()) return;

    const dir: -1 | 0 | 1 = dx < 0 ? 1 : dx > 0 ? -1 : 0;
    setPreviewNeighbor(dir);

    if (neighborEl && neighborDir !== 0) {
      visualOffset = Math.max(-viewportWidth, Math.min(viewportWidth, dx));
    } else {
      // Elastic resistance at the first and last menu edges.
      const abs = Math.abs(dx);
      visualOffset = Math.sign(dx) * ((abs * 0.22) / (1 + abs * 0.006));
    }

    applyDualTransforms(currentEl, neighborEl, neighborDir, visualOffset);
  };

  const finish = (event: PointerEvent, cancelled: boolean): void => {
    if (pointerId === null || event.pointerId !== pointerId) return;
    const wasHorizontal = axis === "horizontal";
    const primary = currentEl;
    const secondary = neighborEl;
    const previewDir = neighborDir;

    pointerId = null;
    axis = "pending";
    originElement = null;
    currentEl = null;
    neighborEl = null;
    neighborDir = 0;

    if (!wasHorizontal) return;
    if (cancelled || !isActive() || isBlocked()) {
      startSettleSpring(primary, secondary, previewDir, 0, 0);
      return;
    }

    const dx = event.clientX - startX;
    const pauseMs = event.timeStamp - lastMs;
    const effectiveVel = pauseMs > 90 ? 0 : velocityX;

    const { nextPage, direction } = resolvePhonePageSwipe({
      pages: getPages(),
      currentPage: getCurrentPage(),
      deltaX: dx,
      velocityPxPerSec: effectiveVel,
    });

    if (nextPage && direction !== 0) {
      triggerHaptic();
      const targetEl = secondary ?? getPageElement?.(nextPage) ?? null;
      if (prefersReducedMotion() || !primary || !targetEl || targetEl === primary) {
        clearSwipeStyles(primary);
        clearSwipeStyles(secondary);
        onNavigate(nextPage);
        return;
      }

      // Activate the destination immediately so the topbar indicator glides on frame 0,
      // while keeping the outgoing page composited until the spring carries it off-screen.
      primary.dataset.swipeLayer = "leaving";
      targetEl.dataset.swipeLayer = "active";
      onNavigate(nextPage);
      startSettleSpring(primary, targetEl, direction, -direction * viewportWidth, effectiveVel);
    } else {
      startSettleSpring(primary, secondary, previewDir, 0, effectiveVel);
    }
  };

  const onPointerUp = (event: PointerEvent): void => finish(event, false);
  const onPointerCancel = (event: PointerEvent): void => finish(event, true);

  root.addEventListener("pointerdown", onPointerDown);
  root.addEventListener("pointermove", onPointerMove);
  root.addEventListener("pointerup", onPointerUp);
  root.addEventListener("pointercancel", onPointerCancel);

  return {
    destroy() {
      stopSpring();
      clearSwipeStyles(currentEl);
      clearSwipeStyles(neighborEl);
      currentEl = null;
      neighborEl = null;
      root.removeEventListener("pointerdown", onPointerDown);
      root.removeEventListener("pointermove", onPointerMove);
      root.removeEventListener("pointerup", onPointerUp);
      root.removeEventListener("pointercancel", onPointerCancel);
    },
  };
}
