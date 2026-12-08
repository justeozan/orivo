import { describe, expect, it } from "vitest";
import { ORIGIN_TTL_MS, rememberOpenOrigin, takeOpenOrigin } from "./detail-origin";

const origin = { gameId: "astro", left: 4, top: 8, width: 300, height: 170 };

describe("open origin", () => {
  it("hands the card's rectangle to the game it was opened for, once", () => {
    rememberOpenOrigin(origin, 1_000);

    expect(takeOpenOrigin("astro", 1_100)).toEqual(origin);
    expect(takeOpenOrigin("astro", 1_100)).toBeNull();
  });

  it("gives nothing to another game, and drops the origin all the same", () => {
    rememberOpenOrigin(origin, 1_000);

    expect(takeOpenOrigin("other", 1_100)).toBeNull();
    expect(takeOpenOrigin("astro", 1_100)).toBeNull();
  });

  it("lets an origin nobody took expire, so a later visit does not fly in from a stale card", () => {
    rememberOpenOrigin(origin, 1_000);

    expect(takeOpenOrigin("astro", 1_000 + ORIGIN_TTL_MS + 1)).toBeNull();
  });
});
