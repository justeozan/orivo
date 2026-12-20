import { describe, expect, it, vi } from "vitest";
import type { AppPage, PageActivation } from "./page-lifecycle";
import { PageLifecycleHost } from "./page-lifecycle";

const libraryRoute = { page: "library" } as const;

describe("PageLifecycleHost", () => {
  it("mounts once and makes inactive pages hidden and inert", async () => {
    const container = document.createElement("section");
    const mount = vi.fn();
    const activate = vi.fn();
    const deactivate = vi.fn(() => ({ scrollTop: 48, focusKey: "game:1" }));
    const page: AppPage = { mount, activate, deactivate };
    const host = new PageLifecycleHost(container, page);

    expect(container.hidden).toBe(true);
    expect(container.inert).toBe(true);
    await host.activate(libraryRoute);
    await host.activate(libraryRoute);

    expect(mount).toHaveBeenCalledTimes(1);
    expect(activate).toHaveBeenCalledTimes(2);
    expect(container.hidden).toBe(false);
    expect(container.inert).toBe(false);
    expect(host.deactivate()).toEqual({ scrollTop: 48, focusKey: "game:1" });
    expect(container.hidden).toBe(true);
    expect(container.inert).toBe(true);
  });

  it("captures restore state before the container loses its layout box", async () => {
    const container = document.createElement("section");
    // `hidden` is `boolean | "until-found"` in the DOM typings, so widen it
    // rather than coercing — the assertion below wants the exact value.
    const observed: Array<{ hidden: boolean | string; inert: boolean }> = [];
    const page: AppPage = {
      mount: () => undefined,
      activate: () => undefined,
      deactivate: () => {
        // A real page reads scrollTop and document.activeElement here. Both are
        // destroyed by `hidden` (display: none) and `inert` (focus fixup), so
        // the host must not have applied either yet.
        observed.push({ hidden: container.hidden, inert: container.inert });
        return { scrollTop: 120, focusKey: "card:7" };
      },
    };
    const host = new PageLifecycleHost(container, page);

    await host.activate(libraryRoute);
    expect(host.deactivate()).toEqual({ scrollTop: 120, focusKey: "card:7" });
    expect(observed).toEqual([{ hidden: false, inert: false }]);
    expect(container.hidden).toBe(true);
    expect(container.inert).toBe(true);
  });

  it("invalidates late asynchronous activations", async () => {
    const container = document.createElement("section");
    const activations: PageActivation[] = [];
    const page: AppPage = {
      mount: () => undefined,
      activate: (activation) => {
        activations.push(activation);
      },
      deactivate: () => null,
    };
    const host = new PageLifecycleHost(container, page);

    await host.activate(libraryRoute);
    const first = activations[0];
    expect(first.isCurrent()).toBe(true);
    await host.activate(libraryRoute);

    expect(first.signal.aborted).toBe(true);
    expect(first.isCurrent()).toBe(false);
    expect(activations[1].isCurrent()).toBe(true);
  });

  it("remains hidden if deactivated before mount completes", async () => {
    const container = document.createElement("section");
    let resolveMount!: () => void;
    const mountPromise = new Promise<void>((resolve) => {
      resolveMount = resolve;
    });
    const page: AppPage = {
      mount: () => mountPromise,
      activate: () => undefined,
      deactivate: () => null,
    };
    const host = new PageLifecycleHost(container, page);

    const activatePromise = host.activate(libraryRoute);

    // Let activate start the mount without completing it.
    await new Promise((resolve) => setTimeout(resolve, 0));

    host.deactivate();
    expect(container.hidden).toBe(true);

    resolveMount();
    await activatePromise;

    expect(container.hidden).toBe(true);
  });
  it("does not load a lazy page until something asks for it", async () => {
    const container = document.createElement("section");
    const mount = vi.fn();
    const load = vi.fn(async () => ({ mount, activate: vi.fn(), deactivate: () => null }));
    const host = new PageLifecycleHost(container, load);

    expect(load).not.toHaveBeenCalled();

    await host.activate(libraryRoute);
    await host.activate(libraryRoute);

    expect(load).toHaveBeenCalledTimes(1);
    expect(mount).toHaveBeenCalledTimes(1);
    expect(container.hidden).toBe(false);
  });

  it("shares one download between a warm-up and the navigation that beats it", async () => {
    const container = document.createElement("section");
    const page: AppPage = { mount: vi.fn(), activate: vi.fn(), deactivate: () => null };
    const load = vi.fn(async () => page);
    const host = new PageLifecycleHost(container, load);

    const [warmed] = await Promise.all([host.load(), host.activate(libraryRoute)]);

    expect(load).toHaveBeenCalledTimes(1);
    expect(warmed).toBe(page);
  });

  it("asks again after a failed load instead of closing the page for good", async () => {
    const container = document.createElement("section");
    const page: AppPage = { mount: vi.fn(), activate: vi.fn(), deactivate: () => null };
    const load = vi
      .fn<() => Promise<AppPage>>()
      .mockRejectedValueOnce(new Error("chunk did not arrive"))
      .mockResolvedValueOnce(page);
    const host = new PageLifecycleHost(container, load);

    await expect(host.activate(libraryRoute)).rejects.toThrow("chunk did not arrive");
    expect(container.hidden).toBe(true);

    await host.activate(libraryRoute);

    expect(load).toHaveBeenCalledTimes(2);
    expect(container.hidden).toBe(false);
  });

  it("stays hidden when a lazy page arrives after the route moved on", async () => {
    const container = document.createElement("section");
    let resolveLoad!: (page: AppPage) => void;
    const host = new PageLifecycleHost(
      container,
      () =>
        new Promise<AppPage>((resolve) => {
          resolveLoad = resolve;
        }),
    );

    const activatePromise = host.activate(libraryRoute);
    await new Promise((resolve) => setTimeout(resolve, 0));
    host.deactivate();

    resolveLoad({ mount: vi.fn(), activate: vi.fn(), deactivate: () => null });
    await activatePromise;

    expect(container.hidden).toBe(true);
  });

  it("premounts a lazy page while keeping it hidden and inert, without double-mounting on activate", async () => {
    const container = document.createElement("section");
    const mount = vi.fn();
    const activate = vi.fn();
    const load = vi.fn(async () => ({ mount, activate, deactivate: () => null }));
    const host = new PageLifecycleHost(container, load);

    await host.premount();
    expect(load).toHaveBeenCalledTimes(1);
    expect(mount).toHaveBeenCalledTimes(1);
    expect(container.hidden).toBe(true);
    expect(container.inert).toBe(true);

    await host.activate(libraryRoute);
    expect(load).toHaveBeenCalledTimes(1);
    expect(mount).toHaveBeenCalledTimes(1);
    expect(activate).toHaveBeenCalledTimes(1);
    expect(container.hidden).toBe(false);
    expect(container.inert).toBe(false);
  });
});
