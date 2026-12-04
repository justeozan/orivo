import { describe, expect, it, vi } from "vitest";
import { runArtworkQueue } from "./artwork-queue";

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("runArtworkQueue", () => {
  it("refreshes the library only for games whose art was saved", async () => {
    const fetch = vi.fn(async (id: string) => id === "a");
    const refresh = vi.fn(async () => {});
    runArtworkQueue(["a", "b", "c"], fetch, refresh);
    await settle();
    expect(fetch).toHaveBeenCalledTimes(3);
    expect(refresh).toHaveBeenCalledTimes(1);
  });

  it("keeps going after a real failure", async () => {
    const fetch = vi.fn(async (id: string) => {
      if (id === "a") throw new Error("boom");
      return true;
    });
    const refresh = vi.fn(async () => {});
    runArtworkQueue(["a", "b"], fetch, refresh, 1);
    await settle();
    expect(refresh).toHaveBeenCalledTimes(1);
  });
});
