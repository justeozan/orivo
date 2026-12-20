import { describe, expect, it, vi } from "vitest";
import { createPhonePageSwipe, resolvePhonePageSwipe } from "./phone-page-swipe";

function pointerEvent(type: string, init: { clientX: number; clientY: number; timeStamp?: number }): PointerEvent {
  const event = new Event(type, { bubbles: true, cancelable: true }) as PointerEvent;
  Object.defineProperties(event, {
    pointerId: { value: 1 },
    pointerType: { value: "touch" },
    button: { value: 0 },
    clientX: { value: init.clientX },
    clientY: { value: init.clientY },
    timeStamp: { value: init.timeStamp ?? 0 },
  });
  return event;
}

describe("resolvePhonePageSwipe", () => {
  const pages = ["library", "store", "settings"] as const;

  it("moves forward on left swipe and backward on right swipe once past threshold", () => {
    expect(
      resolvePhonePageSwipe({ pages, currentPage: "library", deltaX: -72, velocityPxPerSec: -200 }),
    ).toEqual({ nextPage: "store", direction: 1 });

    expect(
      resolvePhonePageSwipe({ pages, currentPage: "store", deltaX: -72, velocityPxPerSec: -200 }),
    ).toEqual({ nextPage: "settings", direction: 1 });

    expect(
      resolvePhonePageSwipe({ pages, currentPage: "settings", deltaX: 72, velocityPxPerSec: 200 }),
    ).toEqual({ nextPage: "store", direction: -1 });
  });

  it("commits shorter fast flicks and ignores hesitant nudges", () => {
    expect(
      resolvePhonePageSwipe({ pages, currentPage: "library", deltaX: -34, velocityPxPerSec: -600 }),
    ).toEqual({ nextPage: "store", direction: 1 });

    expect(
      resolvePhonePageSwipe({ pages, currentPage: "library", deltaX: -34, velocityPxPerSec: -100 }),
    ).toEqual({ nextPage: null, direction: 0 });
  });

  it("does not wrap past the first or last menu", () => {
    expect(
      resolvePhonePageSwipe({ pages, currentPage: "library", deltaX: 120, velocityPxPerSec: 800 }),
    ).toEqual({ nextPage: null, direction: 0 });

    expect(
      resolvePhonePageSwipe({ pages, currentPage: "settings", deltaX: -120, velocityPxPerSec: -800 }),
    ).toEqual({ nextPage: null, direction: 0 });
  });
});

describe("createPhonePageSwipe", () => {
  it("switches menus on horizontal swipe and ignores vertical drags", () => {
    const root = document.createElement("div");
    const page = document.createElement("main");
    root.append(page);

    let current = "library";
    const onNavigate = vi.fn((next: string) => {
      current = next;
    });
    const onHaptic = vi.fn();

    const controller = createPhonePageSwipe({
      root,
      isActive: () => true,
      isBlocked: () => false,
      prefersReducedMotion: () => true,
      getPages: () => ["library", "store", "settings"],
      getCurrentPage: () => current,
      getActivePageElement: () => page,
      onNavigate,
      onHaptic,
    });

    // Vertical drag must NOT switch pages.
    page.dispatchEvent(pointerEvent("pointerdown", { clientX: 200, clientY: 300, timeStamp: 0 }));
    page.dispatchEvent(pointerEvent("pointermove", { clientX: 210, clientY: 160, timeStamp: 80 }));
    page.dispatchEvent(pointerEvent("pointerup", { clientX: 210, clientY: 160, timeStamp: 120 }));
    expect(onNavigate).not.toHaveBeenCalled();

    // Horizontal swipe left switches Library -> Store.
    page.dispatchEvent(pointerEvent("pointerdown", { clientX: 400, clientY: 200, timeStamp: 200 }));
    page.dispatchEvent(pointerEvent("pointermove", { clientX: 300, clientY: 205, timeStamp: 260 }));
    page.dispatchEvent(pointerEvent("pointerup", { clientX: 300, clientY: 205, timeStamp: 280 }));
    expect(onNavigate).toHaveBeenCalledWith("store");
    expect(onHaptic).toHaveBeenCalledTimes(1);

    // Swipe left again switches Store -> Settings.
    page.dispatchEvent(pointerEvent("pointerdown", { clientX: 400, clientY: 200, timeStamp: 300 }));
    page.dispatchEvent(pointerEvent("pointermove", { clientX: 310, clientY: 200, timeStamp: 360 }));
    page.dispatchEvent(pointerEvent("pointerup", { clientX: 310, clientY: 200, timeStamp: 380 }));
    expect(onNavigate).toHaveBeenLastCalledWith("settings");

    // Swipe right goes back to Store.
    page.dispatchEvent(pointerEvent("pointerdown", { clientX: 200, clientY: 200, timeStamp: 400 }));
    page.dispatchEvent(pointerEvent("pointermove", { clientX: 310, clientY: 202, timeStamp: 460 }));
    page.dispatchEvent(pointerEvent("pointerup", { clientX: 310, clientY: 202, timeStamp: 480 }));
    expect(onNavigate).toHaveBeenLastCalledWith("store");

    controller.destroy();
  });

  it("ignores gestures starting inside inputs or the topbar", () => {
    const root = document.createElement("div");
    const topbar = document.createElement("header");
    topbar.className = "topbar";
    const input = document.createElement("input");
    root.append(topbar, input);

    const onNavigate = vi.fn();
    const controller = createPhonePageSwipe({
      root,
      isActive: () => true,
      isBlocked: () => false,
      prefersReducedMotion: () => true,
      getPages: () => ["library", "store", "settings"],
      getCurrentPage: () => "library",
      getActivePageElement: () => root,
      onNavigate,
    });

    for (const origin of [topbar, input]) {
      origin.dispatchEvent(pointerEvent("pointerdown", { clientX: 300, clientY: 40, timeStamp: 0 }));
      origin.dispatchEvent(pointerEvent("pointermove", { clientX: 160, clientY: 42, timeStamp: 60 }));
      origin.dispatchEvent(pointerEvent("pointerup", { clientX: 160, clientY: 42, timeStamp: 80 }));
    }
    expect(onNavigate).not.toHaveBeenCalled();

    controller.destroy();
  });

  it("previews the adjacent page side-by-side during a live horizontal drag", () => {
    const root = document.createElement("div");
    const library = document.createElement("main");
    const store = document.createElement("main");
    store.hidden = true;
    root.append(library, store);

    let current = "library";
    const onPreparePage = vi.fn();
    const onNavigate = vi.fn((next: string) => {
      current = next;
    });

    const controller = createPhonePageSwipe({
      root,
      isActive: () => true,
      isBlocked: () => false,
      prefersReducedMotion: () => false,
      getPages: () => ["library", "store", "settings"],
      getCurrentPage: () => current,
      getActivePageElement: () => (current === "library" ? library : store),
      getPageElement: (name) => (name === "library" ? library : name === "store" ? store : null),
      onPreparePage,
      onNavigate,
      onHaptic: vi.fn(),
    });

    library.dispatchEvent(pointerEvent("pointerdown", { clientX: 400, clientY: 200, timeStamp: 0 }));
    library.dispatchEvent(pointerEvent("pointermove", { clientX: 300, clientY: 202, timeStamp: 40 }));

    expect(onPreparePage).toHaveBeenCalledWith("store");
    expect(library.dataset.swipeLayer).toBe("active");
    expect(store.dataset.swipeLayer).toBe("preview");
    expect(library.style.transform).toContain("translate3d(-100.0px");
    expect(store.style.transform).toContain("translate3d(");

    library.dispatchEvent(pointerEvent("pointerup", { clientX: 280, clientY: 202, timeStamp: 70 }));
    expect(onNavigate).toHaveBeenCalledWith("store");
    expect(library.dataset.swipeLayer).toBe("leaving");
    expect(store.dataset.swipeLayer).toBe("active");

    controller.destroy();
    expect(library.dataset.swipeLayer).toBeUndefined();
    expect(store.dataset.swipeLayer).toBeUndefined();
  });
});
