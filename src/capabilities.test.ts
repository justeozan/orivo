import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path: string) => readFileSync(join(ROOT, path), "utf8");

type Permission = string | { identifier: string; allow?: { url?: string }[] };

describe("main-window capability", () => {
  const permissions: Permission[] = JSON.parse(
    read("src-tauri/capabilities/main-window.json"),
  ).permissions;
  const openerEntries = permissions.filter((p) =>
    (typeof p === "string" ? p : p.identifier).startsWith("opener:"),
  );

  // The opener plugin intercepts target=_blank clicks and calls
  // plugin:opener|open_url; without a scope the click is refused by the ACL
  // and surfaces as a non-Error rejection in Sentry.
  it("lets the Steam API key help link open, and nothing else", () => {
    expect(read("src/app.ts")).toContain('"https://steamcommunity.com/dev/apikey"');
    expect(openerEntries).toEqual([
      {
        identifier: "opener:allow-open-url",
        allow: [{ url: "https://steamcommunity.com/dev/apikey" }],
      },
    ]);
  });

  it("grants no unscoped or wildcard opener permission", () => {
    for (const entry of openerEntries) {
      expect(typeof entry).toBe("object");
      const urls = (entry as { allow?: { url?: string }[] }).allow ?? [];
      expect(urls.length).toBeGreaterThan(0);
      for (const { url } of urls) expect(url).not.toMatch(/\*/);
    }
  });
});
