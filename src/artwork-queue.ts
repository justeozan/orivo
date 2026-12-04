/**
 * Fills artwork for freshly added cards, a few lookups at a time so a folder of
 * fifty shortcuts does not fire fifty requests at once. Best-effort: a game
 * with no online match keeps its placeholder.
 *
 * `fetch` resolves true only when art was actually saved, so the library is
 * reloaded for those games alone.
 */
export function runArtworkQueue(
  gameIds: string[],
  fetch: (gameId: string) => Promise<boolean>,
  refresh: () => Promise<void>,
  concurrency = 3,
): void {
  const queue = [...gameIds];
  const worker = async (): Promise<void> => {
    for (let gameId = queue.shift(); gameId; gameId = queue.shift()) {
      try {
        if (await fetch(gameId)) await refresh();
      } catch {
        // A real failure for this one; the next still gets its turn.
      }
    }
  };
  for (let index = 0; index < Math.min(concurrency, queue.length); index += 1) void worker();
}
