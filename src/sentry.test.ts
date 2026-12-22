import { afterEach, describe, expect, it, vi } from "vitest";

/**
 * The SDK is fetched on demand, so these tests are about the window between
 * "reporting is on" and "the SDK exists" — the only thing deferring it could
 * plausibly break. `vitest.config.ts` pins `VITE_SENTRY_DSN` empty, and the
 * DSN is inlined at build time anyway, so every test goes through the seam.
 */
function fakeSdk() {
  const feedback = { attachTo: vi.fn() };
  return {
    init: vi.fn(),
    setTag: vi.fn(),
    captureException: vi.fn(),
    feedbackIntegration: vi.fn(() => ({ name: "Feedback" })),
    replayIntegration: vi.fn(() => ({ name: "Replay" })),
    getFeedback: vi.fn(() => feedback),
    feedback,
  };
}

type FakeSdk = ReturnType<typeof fakeSdk>;

/**
 * Throw at the window the way the browser does. Cancelling it keeps jsdom from
 * also reporting it as an uncaught exception and failing the run over an error
 * the test threw on purpose.
 */
function throwAtWindow(error: unknown): void {
  window.addEventListener("error", (event) => event.preventDefault(), { once: true });
  window.dispatchEvent(new ErrorEvent("error", { error, cancelable: true }));
}

/** A fresh module per test: whether Sentry started is module state, once. */
async function freshModule(): Promise<typeof import("./sentry")> {
  vi.resetModules();
  return import("./sentry");
}

function load(sdk: FakeSdk): () => Promise<never> {
  return () => Promise.resolve(sdk) as unknown as Promise<never>;
}

afterEach(() => {
  vi.resetModules();
});

describe("initErrorReporting", () => {
  it("never fetches the SDK without a DSN", async () => {
    const { initErrorReporting, attachFeedbackTo } = await freshModule();
    const loader = vi.fn();

    expect(initErrorReporting("browser", { dsn: "", load: loader as never })).toBe(false);
    expect(loader).not.toHaveBeenCalled();
    await expect(
      attachFeedbackTo(document.createElement("button"), () => ({})),
    ).resolves.toBe(false);
  });

  it("answers before the SDK has arrived", async () => {
    const { initErrorReporting } = await freshModule();
    const sdk = fakeSdk();

    // The shell needs this answer while it is still building the topbar, so it
    // cannot be a promise — and the SDK has provably not landed yet.
    expect(initErrorReporting("desktop", { dsn: "https://k@o.test/1", load: load(sdk) })).toBe(
      true,
    );
    expect(sdk.init).not.toHaveBeenCalled();

    await vi.waitFor(() => expect(sdk.init).toHaveBeenCalledTimes(1));
    expect(sdk.setTag).toHaveBeenCalledWith("runtime", "desktop");
  });

  it("records replays with every piece of content masked", async () => {
    const { initErrorReporting } = await freshModule();
    const sdk = fakeSdk();

    initErrorReporting("desktop", { dsn: "https://k@o.test/1", load: load(sdk) });
    await vi.waitFor(() => expect(sdk.init).toHaveBeenCalledTimes(1));

    expect(sdk.replayIntegration).toHaveBeenCalledWith(
      expect.objectContaining({ maskAllText: true, maskAllInputs: true, blockAllMedia: true }),
    );
    expect(sdk.init).toHaveBeenCalledWith(
      expect.objectContaining({ replaysSessionSampleRate: 0.1, replaysOnErrorSampleRate: 1.0 }),
    );
  });

  it("starts only once", async () => {
    const { initErrorReporting } = await freshModule();
    const sdk = fakeSdk();
    const options = { dsn: "https://k@o.test/1", load: load(sdk) };

    expect(initErrorReporting("browser", options)).toBe(true);
    expect(initErrorReporting("browser", options)).toBe(false);

    await vi.waitFor(() => expect(sdk.init).toHaveBeenCalledTimes(1));
  });

  it("hands the SDK the errors thrown while it was in flight", async () => {
    const { initErrorReporting } = await freshModule();
    const sdk = fakeSdk();
    let arrive!: (value: FakeSdk) => void;
    initErrorReporting("browser", {
      dsn: "https://k@o.test/1",
      load: () => new Promise<FakeSdk>((resolve) => (arrive = resolve)) as never,
    });

    const early = new Error("thrown during the first render");
    throwAtWindow(early);
    window.dispatchEvent(
      new PromiseRejectionEvent("unhandledrejection", {
        promise: Promise.resolve(),
        reason: "a rejected library load",
      }),
    );

    arrive(sdk);
    await vi.waitFor(() => expect(sdk.captureException).toHaveBeenCalledTimes(2));
    expect(sdk.captureException).toHaveBeenNthCalledWith(1, early, undefined);
    expect(sdk.captureException).toHaveBeenNthCalledWith(2, "a rejected library load", undefined);
  });

  it("stops holding errors once Sentry watches for them itself", async () => {
    const { initErrorReporting } = await freshModule();
    const sdk = fakeSdk();
    initErrorReporting("browser", { dsn: "https://k@o.test/1", load: load(sdk) });
    await vi.waitFor(() => expect(sdk.init).toHaveBeenCalledTimes(1));

    // Sentry's own handlers are live now. A second set would report this twice.
    throwAtWindow(new Error("later"));
    await Promise.resolve();

    expect(sdk.captureException).not.toHaveBeenCalled();
  });

  it("keeps a handled report rather than dropping it into the gap", async () => {
    const { initErrorReporting, reportFailure } = await freshModule();
    const sdk = fakeSdk();
    let arrive!: (value: FakeSdk) => void;
    initErrorReporting("browser", {
      dsn: "https://k@o.test/1",
      load: () => new Promise<FakeSdk>((resolve) => (arrive = resolve)) as never,
    });

    reportFailure("save_catalog", new Error("the catalogue would not save"));
    expect(sdk.captureException).not.toHaveBeenCalled();

    arrive(sdk);
    await vi.waitFor(() => expect(sdk.captureException).toHaveBeenCalledTimes(1));
  });

  it("leaves the app running when the SDK chunk never arrives", async () => {
    const { initErrorReporting, attachFeedbackTo } = await freshModule();

    expect(
      initErrorReporting("browser", {
        dsn: "https://k@o.test/1",
        load: () => Promise.reject(new Error("chunk did not arrive")) as never,
      }),
    ).toBe(true);

    await expect(
      attachFeedbackTo(document.createElement("button"), () => ({})),
    ).resolves.toBe(false);
  });
});

describe("attachFeedbackTo", () => {
  it("waits for the SDK, then tags the report with what is on screen", async () => {
    const { initErrorReporting, attachFeedbackTo } = await freshModule();
    const sdk = fakeSdk();
    initErrorReporting("desktop", { dsn: "https://k@o.test/1", load: load(sdk) });

    const button = document.createElement("button");
    await expect(attachFeedbackTo(button, () => ({ page: "store", game: "" }))).resolves.toBe(true);
    expect(sdk.feedback.attachTo).toHaveBeenCalledWith(button);

    button.click();
    expect(sdk.setTag).toHaveBeenCalledWith("page", "store");
    // An empty value is an absence, not a tag reading "".
    expect(sdk.setTag).not.toHaveBeenCalledWith("game", "");
  });
});

describe("reportFailure", () => {
  const dsn = "https://k@o.test/1";

  async function started() {
    const mod = await freshModule();
    const sdk = fakeSdk();
    mod.initErrorReporting("desktop", { dsn, load: load(sdk) });
    await vi.waitFor(() => expect(sdk.init).toHaveBeenCalledTimes(1));
    return { ...mod, sdk };
  }

  it("does nothing when Sentry is not configured", async () => {
    const { reportFailure } = await freshModule();
    // No init, so there is no SDK to hold anything for either: the call must
    // not throw and must not queue what nothing will ever send.
    expect(() => reportFailure("get_library", "it failed")).not.toThrow();
  });

  it("names the command, and groups by it and by what the host said", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("launch_game", "The game folder is gone");

    expect(sdk.captureException).toHaveBeenCalledTimes(1);
    const [failure, scope] = sdk.captureException.mock.calls[0] as [Error, Record<string, unknown>];
    expect(failure).toBeInstanceOf(Error);
    expect(failure.message).toBe("launch_game: The game folder is gone");
    expect(scope).toEqual({
      tags: { failure: "launch_game" },
      fingerprint: ["launch_game", "The game folder is gone"],
    });
  });

  it("sends a failure once per session, however often it repeats", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("sync_store", "offline");
    reportFailure("sync_store", "offline");
    reportFailure("sync_store", "offline");

    expect(sdk.captureException).toHaveBeenCalledTimes(1);
  });

  it("treats the same failure on two games or two machines as one", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("launch_game", "Could not start /Users/ana/Games/Alpha/alpha.exe (code 3)");
    reportFailure("launch_game", "Could not start C:\\Users\\bo\\Games\\Beta\\beta.exe (code 7)");

    // Paths and numbers are what differ per player; neither is what went wrong.
    expect(sdk.captureException).toHaveBeenCalledTimes(1);
  });

  it("keeps different failures of one command apart", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("launch_game", "The game folder is gone");
    reportFailure("launch_game", "Wine is not installed");

    expect(sdk.captureException).toHaveBeenCalledTimes(2);
  });

  it("stops after twenty kinds, so a runaway cannot spend the quota", async () => {
    const { reportFailure, sdk } = await started();

    for (let kind = 0; kind < 40; kind += 1) reportFailure(`command_${kind}`, "failed");

    expect(sdk.captureException).toHaveBeenCalledTimes(20);
  });

  it("describes what the host rejects with, whatever its shape", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("a", new Error("an Error"));
    reportFailure("b", { code: 12, reason: "no" });

    const messages = sdk.captureException.mock.calls.map(([failure]) => (failure as Error).message);
    expect(messages).toEqual(["a: an Error", 'b: {"code":12,"reason":"no"}']);
  });

  it("does not report the registry's not-published refusal", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure(
      "install_plugin_from_registry",
      "This plugin has not been published yet. Install it from a .orivo-plugin file.",
    );

    expect(sdk.captureException).not.toHaveBeenCalled();
  });

  it("still reports other failures of that command", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("install_plugin_from_registry", "The plugin could not be downloaded.");

    expect(sdk.captureException).toHaveBeenCalledTimes(1);
  });

  it("still reports that sentence from another command", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure(
      "install_plugin",
      "This plugin has not been published yet. Install it from a .orivo-plugin file.",
    );

    expect(sdk.captureException).toHaveBeenCalledTimes(1);
  });

  it("does not report a missing cover, whatever the title", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("fetch_game_artwork", "No cover art was found for \u201cDeath Road to Canada-3611\u201d.");
    reportFailure("fetch_game_artwork", "No cover art was found for \u201cAnother Game\u201d.");

    expect(sdk.captureException).not.toHaveBeenCalled();
  });

  it("does not report a deleted iPhone app's refusal, whatever the title", async () => {
    const { reportFailure, sdk } = await started();

    for (const title of ["Thronefall", "Pokémon: Café (Édition)", "A"]) {
      reportFailure("launch_game", `${title} is no longer on this device. Press Install to get it again.`);
    }

    expect(sdk.captureException).not.toHaveBeenCalled();
  });

  it("still reports other failures of fetch_game_artwork", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("fetch_game_artwork", "The located artwork came from an untrusted source.");

    expect(sdk.captureException).toHaveBeenCalledTimes(1);
  });

  it("does not report Steam's expected account refusals on sync", async () => {
    const { reportFailure, sdk } = await started();

    for (const message of [
      "Your Steam session expired. Reconnect Steam, then try the sync again.",
      "Connect a Steam account before syncing its library.",
      "Steam rejected the account connection. Connect Steam again.",
      "Orivo could not access the secure Steam connection in the system keychain. Connect Steam again.",
    ]) {
      reportFailure("sync_steam_account_library", message);
    }

    expect(sdk.captureException).not.toHaveBeenCalled();
  });

  it("still reports Steam network failures on sync", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("sync_steam_account_library", "Steam could not be reached. Check your connection and try again.");

    expect(sdk.captureException).toHaveBeenCalledTimes(1);
  });

  it("still reports the expired-session text from another command", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("sync_source_library", "Your Steam session expired. Reconnect Steam, then try the sync again.");

    expect(sdk.captureException).toHaveBeenCalledTimes(1);
  });

  it("still reports other failures of launch_game", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("launch_game", "Thronefall could not be opened.");

    expect(sdk.captureException).toHaveBeenCalledTimes(1);
  });

  it("still reports the missing-cover sentence from another command", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("set_game_cover", "No cover art was found for \u201cX\u201d.");

    expect(sdk.captureException).toHaveBeenCalledTimes(1);
  });

  it("still reports the deleted-app text from another command", async () => {
    const { reportFailure, sdk } = await started();

    reportFailure("install_game", "Thronefall is no longer on this device. Press Install to get it again.");

    expect(sdk.captureException).toHaveBeenCalledTimes(1);
  });

  it("holds a failure that happens before the SDK arrives, with its tags", async () => {
    const { initErrorReporting, reportFailure } = await freshModule();
    const sdk = fakeSdk();
    let arrive!: (value: FakeSdk) => void;
    initErrorReporting("desktop", {
      dsn,
      load: () => new Promise<FakeSdk>((resolve) => (arrive = resolve)) as never,
    });

    reportFailure("get_library", "the catalogue is unreadable");
    expect(sdk.captureException).not.toHaveBeenCalled();

    arrive(sdk);
    await vi.waitFor(() => expect(sdk.captureException).toHaveBeenCalledTimes(1));
    expect(sdk.captureException.mock.calls[0][1]).toEqual({
      tags: { failure: "get_library" },
      fingerprint: ["get_library", "the catalogue is unreadable"],
    });
  });
});

describe("scrubbing", () => {
  it("shortens the folders under a home directory on every platform", async () => {
    const { scrubHomePaths } = await freshModule();

    expect(scrubHomePaths("open /Users/ana/Games/a.exe")).toBe("open /Users/~/Games/a.exe");
    expect(scrubHomePaths("open /home/bo/.steam/x")).toBe("open /home/~/.steam/x");
    expect(scrubHomePaths("open C:\\Users\\Cy\\Games\\c.exe")).toBe("open C:\\Users\\~\\Games\\c.exe");
    // The same path after JSON.stringify doubled its backslashes.
    expect(scrubHomePaths("open C:\\\\Users\\\\Cy\\\\Games")).toBe("open C:\\\\Users\\\\~\\\\Games");
    expect(scrubHomePaths("open D:/Users/Di/Games")).toBe("open D:/Users/~/Games");
  });

  it("leaves text without a home path alone", async () => {
    const { scrubHomePaths } = await freshModule();

    expect(scrubHomePaths("os error 2 reading /opt/games/a")).toBe("os error 2 reading /opt/games/a");
  });

  it("scrubs the event as the SDK hands it over, before it leaves", async () => {
    const { initErrorReporting } = await freshModule();
    const sdk = fakeSdk();
    initErrorReporting("desktop", { dsn: "https://k@o.test/1", load: load(sdk) });
    await vi.waitFor(() => expect(sdk.init).toHaveBeenCalledTimes(1));

    const { beforeSend } = sdk.init.mock.calls[0][0] as {
      beforeSend: (event: Record<string, unknown>) => Record<string, unknown>;
    };
    const scrubbed = beforeSend({
      message: "read /Users/ana/lib.json",
      exception: { values: [{ type: "Error", value: "open /home/bo/x" }] },
      breadcrumbs: [{ message: "scan C:\\Users\\Cy\\Games" }],
      extra: { path: "/Users/di/Games", count: 3 },
    });

    expect(scrubbed).toEqual({
      message: "read /Users/~/lib.json",
      exception: { values: [{ type: "Error", value: "open /home/~/x" }] },
      breadcrumbs: [{ message: "scan C:\\Users\\~\\Games" }],
      extra: { path: "/Users/~/Games", count: 3 },
    });
  });
});
