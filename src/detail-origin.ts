/**
 * Where a Store card sat when its game was opened, so the game page can grow
 * out of that card. The Store leaves it just before it navigates; the game page
 * takes it once, on the first paint of that game. An origin nobody takes within
 * a moment (the navigation was dropped) expires, so a later visit to the game
 * never animates from a card that is no longer on screen.
 */
export interface OpenOrigin {
  gameId: string;
  left: number;
  top: number;
  width: number;
  height: number;
}

/** How long an origin waits to be taken before it is thrown away. */
export const ORIGIN_TTL_MS = 1_500;

let pending: { origin: OpenOrigin; at: number } | null = null;

export function rememberOpenOrigin(origin: OpenOrigin, now = Date.now()): void {
  pending = { origin, at: now };
}

/** Takes the origin whatever the game, so a stale one never outlives its visit. */
export function takeOpenOrigin(gameId: string, now = Date.now()): OpenOrigin | null {
  const current = pending;
  pending = null;
  if (!current || now - current.at > ORIGIN_TTL_MS) return null;
  return current.origin.gameId === gameId ? current.origin : null;
}
