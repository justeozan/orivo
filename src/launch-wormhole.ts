/* ---------------------------------------------------------------------------
   The wormhole behind a stream's splash.

   A streamed game lives on another machine, so the splash draws the crossing
   as a wormhole: warped spacetime rings and light streaks streaming outward
   from a luminous throat in Orivo's violet-to-blue palette. Travel starts as
   a gentle drift while Moonlight looks for the PC; each stage sends a
   shockwave ring toward the viewer and accelerates the warp. When the first
   picture arrives the tunnel hits hyper-warp and a circular event-horizon
   portal opens from the throat to fill the screen with black — the black
   Moonlight's own window starts on. Returning plays it in reverse: the
   glowing portal ring closes back into the throat as the warp slows down over
   the game's art.

   Two canvases: the tunnel runs behind the words, the portal opens in front
   of everything. Pure 2D drawing at the screen's pixel ratio (at most 2),
   and nothing loops when motion is reduced: a single calm frame is drawn,
   and dive/unfold step cleanly to or from black.
   --------------------------------------------------------------------------- */

import type { LaunchWeave, LaunchWeaveOptions, WeaveStage } from "./launch-weave";

const RINGS = 26;
const RING_POINTS = 64;
const MERIDIANS = 14;
const STREAKS = 110;
const DIVE_MS = 1_100;
const UNFOLD_MS = 1_150;

/** Orivo's cosmic palette: violet on this side, electric blue and frost at the throat. */
const VIOLET = [125, 84, 244] as const;
const LILAC = [198, 178, 255] as const;
const BLUE = [79, 125, 255] as const;
const FROST = [169, 220, 255] as const;

/** Forward travel speed at each stage: calm drift while connecting, full warp at the picture. */
const WARP_SPEED: Record<WeaveStage, number> = {
  connecting: 0.34,
  busy: 0.14,
  closing: 0.62,
  launching: 0.96,
  handshake: 1.48,
  visible: 2.1,
};

interface Streak {
  /** Base angle around the tunnel, in radians. */
  angle: number;
  /** Depth in [0, 1): 0 is far inside the throat, 1 is passing the viewer. */
  depth: number;
  /** Radial lane multiplier so streaks fill the tunnel walls rather than one cylinder. */
  radius: number;
  speed: number;
  width: number;
  alpha: number;
  hue: number;
}

interface Shockwave {
  /** Depth in [0, 1.15]: travels from the throat outward past the screen edges. */
  depth: number;
  speed: number;
  strength: number;
}

const easeInOut = (t: number): number => (t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2);
const easeOut = (t: number): number => 1 - (1 - t) ** 3;
const easeIn = (t: number): number => t * t * t;
const clamp01 = (t: number): number => Math.min(1, Math.max(0, t));
const mix = (a: number, b: number, t: number): number => a + (b - a) * t;

/** Deterministic streaks so the wormhole feels consistent every launch. */
function makeStreaks(): Streak[] {
  let seed = 1337;
  const random = (): number => {
    seed = (seed * 16807) % 2147483647;
    return (seed - 1) / 2147483646;
  };
  return Array.from({ length: STREAKS }, () => ({
    angle: random() * Math.PI * 2,
    depth: random(),
    radius: 0.48 + random() * 0.65,
    speed: 0.55 + random() * 0.95,
    width: 0.7 + random() * 1.4,
    alpha: 0.28 + random() * 0.62,
    hue: random(),
  }));
}

function colourAt(t: number): readonly [number, number, number] {
  const stops = [VIOLET, LILAC, BLUE, FROST];
  const scaled = clamp01(t) * (stops.length - 1);
  const index = Math.min(stops.length - 2, Math.floor(scaled));
  const local = scaled - index;
  const from = stops[index];
  const to = stops[index + 1];
  return [mix(from[0], to[0], local), mix(from[1], to[1], local), mix(from[2], to[2], local)];
}

/**
 * Perspective projection for a ring/streak depth `u` in [0, 1].
 * `u = 0` sits deep in the wormhole throat; `u = 1` sweeps past the screen corners.
 */
function projectRadius(u: number, maxRadius: number): number {
  const z = mix(1.0, 0.055, clamp01(u));
  const raw = (0.055 / z - 0.055) / (1 - 0.055);
  return maxRadius * (0.045 + raw * 1.18);
}

export function createLaunchWormhole(options: LaunchWeaveOptions): LaunchWeave {
  const { strings, seam } = options;
  const line = options.line ?? 0.44;
  const streaks = makeStreaks();
  const shockwaves: Shockwave[] = [];
  let frame = 0;
  let running = false;
  let width = 0;
  let height = 0;
  let ratio = 1;
  let last = 0;
  /** Accumulated tunnel travel distance. */
  let travel = 0;
  /** Slow rotational/organic clock. */
  let clock = 0;
  /** Current smoothed travel speed. */
  let speed = WARP_SPEED.connecting;
  let targetSpeed = WARP_SPEED.connecting;
  /** Overall opacity fade-in when the splash opens. */
  let presence = 0;
  /** Time pace (slows when waiting on a host-busy prompt). */
  let pace = 1;
  let targetPace = 1;
  /** 0 → 1 hyper-warp surge right before and during portal dive. */
  let surge = 0;
  /** 0 → 1 circular event-horizon opening over the screen. */
  let portal = 0;
  let transition: {
    started: number;
    ms: number;
    done: () => void;
    kind: "dive" | "unfold";
  } | null = null;

  const contexts = (): [CanvasRenderingContext2D | null, CanvasRenderingContext2D | null] => [
    strings.getContext("2d"),
    seam.getContext("2d"),
  ];

  const resize = (): void => {
    ratio = Math.min(2, window.devicePixelRatio || 1);
    width = strings.clientWidth || window.innerWidth;
    height = strings.clientHeight || window.innerHeight;
    for (const canvas of [strings, seam]) {
      canvas.width = Math.round(width * ratio);
      canvas.height = Math.round(height * ratio);
    }
  };

  /** Gently drifting throat coordinates so the tunnel feels curved in space. */
  const throatCenter = (): readonly [number, number] => {
    const sway = (1 - portal) * (1 - surge * 0.6);
    const cx = width * 0.5 + Math.sin(clock * 0.55) * width * 0.022 * sway;
    const cy = height * line + Math.cos(clock * 0.42) * height * 0.018 * sway;
    return [cx, cy] as const;
  };

  const drawWormhole = (context: CanvasRenderingContext2D): void => {
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    context.clearRect(0, 0, width, height);
    if (presence <= 0.001) return;

    const [cx, cy] = throatCenter();
    const maxRadius = Math.hypot(Math.max(cx, width - cx), Math.max(cy, height - cy));
    const energy = clamp01((speed - 0.14) / 2.2 + surge * 0.65);
    const aspectY = 0.78 + 0.14 * clamp01(width > 0 ? height / width : 0.65);

    context.globalCompositeOperation = "lighter";

    // 1. Ambient luminous glow at the wormhole throat.
    const glowRadius = maxRadius * mix(0.28, 0.48, energy);
    const throatGlow = context.createRadialGradient(cx, cy, 0, cx, cy, glowRadius);
    throatGlow.addColorStop(0, `rgba(225, 238, 255, ${(0.22 + 0.32 * energy) * presence})`);
    throatGlow.addColorStop(0.22, `rgba(116, 146, 255, ${(0.18 + 0.22 * energy) * presence})`);
    throatGlow.addColorStop(0.55, `rgba(125, 84, 244, ${(0.11 + 0.1 * energy) * presence})`);
    throatGlow.addColorStop(1, "rgba(125, 84, 244, 0)");
    context.fillStyle = throatGlow;
    context.beginPath();
    context.arc(cx, cy, glowRadius, 0, Math.PI * 2);
    context.fill();

    // 2. Helical spacetime meridians radiating out of the throat.
    const twistAmount = mix(0.65, 1.35, energy);
    for (let m = 0; m < MERIDIANS; m += 1) {
      const baseAngle = (m / MERIDIANS) * Math.PI * 2 + clock * 0.14;
      const [r, g, b] = colourAt((m % 4) / 3);
      context.strokeStyle = `rgba(${r | 0}, ${g | 0}, ${b | 0}, ${(0.075 + 0.08 * energy) * presence})`;
      context.lineWidth = 0.8 + 0.45 * energy;
      context.beginPath();
      const steps = 18;
      for (let s = 0; s <= steps; s += 1) {
        const u = s / steps;
        const rad = projectRadius(u, maxRadius);
        const angle = baseAngle + (1 - u) * twistAmount + Math.sin(u * 4 - clock * 1.4) * 0.08;
        const x = cx + Math.cos(angle) * rad;
        const y = cy + Math.sin(angle) * rad * aspectY;
        if (s === 0) context.moveTo(x, y);
        else context.lineTo(x, y);
      }
      context.stroke();
    }

    // 3. Perspective tunnel rings streaming toward the viewer.
    for (let i = 0; i < RINGS; i += 1) {
      const u = (i / RINGS + travel * 0.28) % 1;
      const rad = projectRadius(u, maxRadius);
      // Fade softly out of the throat and out at the screen edges.
      const edgeFade = Math.sin(Math.PI * clamp01(u));
      const depthAlpha = (0.1 + 0.34 * u) * edgeFade * presence * mix(0.75, 1.25, energy);
      if (depthAlpha <= 0.008) continue;

      const [r, g, b] = colourAt(1 - u * 0.85);
      const ringTwist = clock * 0.35 + (1 - u) * 2.4;
      const wobbleAmp = rad * (0.045 + 0.03 * (1 - u));
      // Subtle gravitational curve shifting deeper rings slightly off-axis.
      const driftX = Math.sin(clock * 0.7 + (1 - u) * 2.6) * maxRadius * 0.035 * (1 - u);
      const driftY = Math.cos(clock * 0.55 + (1 - u) * 2.2) * maxRadius * 0.025 * (1 - u);

      context.strokeStyle = `rgba(${r | 0}, ${g | 0}, ${b | 0}, ${Math.min(1, depthAlpha)})`;
      context.lineWidth = mix(0.55, 1.9, u) * mix(0.9, 1.35, energy);
      context.beginPath();
      for (let p = 0; p <= RING_POINTS; p += 1) {
        const theta = (p / RING_POINTS) * Math.PI * 2;
        const ripple =
          Math.sin(theta * 3 + ringTwist) * 0.6 + Math.cos(theta * 5 - ringTwist * 1.3) * 0.4;
        const localR = rad + ripple * wobbleAmp;
        const x = cx + driftX + Math.cos(theta) * localR;
        const y = cy + driftY + Math.sin(theta) * localR * aspectY;
        if (p === 0) context.moveTo(x, y);
        else context.lineTo(x, y);
      }
      context.closePath();
      context.stroke();
    }

    // 4. Stage shockwave rings expanding from the throat.
    for (const wave of shockwaves) {
      const u = clamp01(wave.depth);
      const rad = projectRadius(u, maxRadius);
      const fade = (1 - u) * Math.min(1, u * 5) * wave.strength * presence;
      if (fade <= 0.01) continue;
      context.strokeStyle = `rgba(210, 232, 255, ${Math.min(1, fade * 0.85)})`;
      context.lineWidth = mix(1.4, 4.5, u);
      context.beginPath();
      context.ellipse(cx, cy, rad, rad * aspectY, 0, 0, Math.PI * 2);
      context.stroke();
    }

    // 5. Warp light streaks flying out of the wormhole.
    context.lineCap = "round";
    const streakFactor = mix(0.035, 0.16, energy);
    for (const streak of streaks) {
      const u = streak.depth;
      const tailU = Math.max(0.005, u - streakFactor * streak.speed);
      const rHead = projectRadius(u, maxRadius) * streak.radius;
      const rTail = projectRadius(tailU, maxRadius) * streak.radius;
      const swirlHead = streak.angle + (1 - u) * 0.75 + clock * 0.12;
      const swirlTail = streak.angle + (1 - tailU) * 0.75 + clock * 0.12;

      const x1 = cx + Math.cos(swirlTail) * rTail;
      const y1 = cy + Math.sin(swirlTail) * rTail * aspectY;
      const x2 = cx + Math.cos(swirlHead) * rHead;
      const y2 = cy + Math.sin(swirlHead) * rHead * aspectY;

      const [r, g, b] = colourAt(mix(streak.hue, 1, energy * 0.45));
      const alpha = streak.alpha * Math.sin(Math.PI * clamp01(u)) * presence * mix(0.65, 1.3, energy);
      if (alpha <= 0.015) continue;

      context.strokeStyle = `rgba(${Math.min(255, r + 40) | 0}, ${Math.min(255, g + 35) | 0}, ${Math.min(255, b + 20) | 0}, ${Math.min(1, alpha)})`;
      context.lineWidth = streak.width * mix(0.75, 1.45, u);
      context.beginPath();
      context.moveTo(x1, y1);
      context.lineTo(x2, y2);
      context.stroke();
    }

    // 6. Dark event-horizon core inside the throat, giving real depth to the tunnel.
    context.globalCompositeOperation = "source-over";
    const coreRadius = maxRadius * mix(0.042, 0.072, surge);
    const core = context.createRadialGradient(cx, cy, 0, cx, cy, coreRadius * 1.45);
    core.addColorStop(0, `rgba(4, 3, 12, ${0.92 * presence})`);
    core.addColorStop(0.62, `rgba(8, 6, 22, ${0.65 * presence})`);
    core.addColorStop(1, "rgba(8, 6, 22, 0)");
    context.fillStyle = core;
    context.beginPath();
    context.arc(cx, cy, coreRadius * 1.45, 0, Math.PI * 2);
    context.fill();
  };

  /**
   * The event-horizon portal: pitch black expanding radially from the throat
   * to swallow the whole screen, rimmed by a glowing violet-blue-white ring.
   */
  const drawPortal = (context: CanvasRenderingContext2D): void => {
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    context.clearRect(0, 0, width, height);
    if (portal <= 0.001 && surge <= 0.001) return;

    const [cx, cy] = throatCenter();
    const fullRadius = Math.hypot(Math.max(cx, width - cx), Math.max(cy, height - cy)) * 1.04;

    // Pre-dive throat flare as we enter the wormhole mouth.
    if (surge > 0.001 && portal < 0.999) {
      const flareAlpha = surge * (1 - portal * 0.85);
      const flareRadius = fullRadius * mix(0.06, 0.22, surge);
      const flare = context.createRadialGradient(cx, cy, 0, cx, cy, flareRadius);
      flare.addColorStop(0, `rgba(255, 255, 255, ${0.55 * flareAlpha})`);
      flare.addColorStop(0.35, `rgba(169, 220, 255, ${0.42 * flareAlpha})`);
      flare.addColorStop(0.7, `rgba(125, 84, 244, ${0.22 * flareAlpha})`);
      flare.addColorStop(1, "rgba(125, 84, 244, 0)");
      context.save();
      context.globalCompositeOperation = "lighter";
      context.fillStyle = flare;
      context.beginPath();
      context.arc(cx, cy, flareRadius, 0, Math.PI * 2);
      context.fill();
      context.restore();
    }

    if (portal <= 0.001) return;

    const radius = fullRadius * portal;
    // Pitch-black interior: matches Moonlight's first frame seamlessly.
    context.fillStyle = "#000";
    context.beginPath();
    context.arc(cx, cy, radius, 0, Math.PI * 2);
    context.fill();

    // Glowing accretion rim along the expanding/contracting portal boundary.
    const rimStrength = Math.sin(Math.PI * clamp01(portal));
    if (rimStrength <= 0.005) return;

    context.save();
    context.globalCompositeOperation = "lighter";
    const bandWidth = Math.max(12, fullRadius * 0.095 * rimStrength);
    const inner = Math.max(0, radius - bandWidth * 0.35);
    const outer = radius + bandWidth;
    const rim = context.createRadialGradient(cx, cy, inner, cx, cy, outer);
    rim.addColorStop(0, "rgba(0, 0, 0, 0)");
    rim.addColorStop(0.26, `rgba(255, 255, 255, ${0.92 * rimStrength})`);
    rim.addColorStop(0.45, `rgba(169, 220, 255, ${0.72 * rimStrength})`);
    rim.addColorStop(0.72, `rgba(125, 84, 244, ${0.42 * rimStrength})`);
    rim.addColorStop(1, "rgba(79, 125, 255, 0)");
    context.fillStyle = rim;
    context.beginPath();
    context.arc(cx, cy, outer, 0, Math.PI * 2);
    context.fill();
    context.restore();
  };

  const draw = (): void => {
    const [tunnelContext, portalContext] = contexts();
    if (tunnelContext) drawWormhole(tunnelContext);
    if (portalContext) drawPortal(portalContext);
  };

  const step = (now: number): void => {
    if (!running) return;
    const delta = Math.min(0.05, last ? (now - last) / 1000 : 0);
    last = now;

    pace += (targetPace - pace) * Math.min(1, delta * 3);
    speed += (targetSpeed - speed) * Math.min(1, delta * 2.2);
    const effectiveSpeed = (speed + surge * 3.2) * pace;
    clock += delta * pace;
    travel += delta * effectiveSpeed;
    if (!transition) presence = Math.min(1, presence + delta * 1.4);

    // Advance warp streaks outward from the throat.
    for (const streak of streaks) {
      streak.depth += delta * effectiveSpeed * streak.speed * 0.55;
      if (streak.depth >= 1) {
        streak.depth -= Math.floor(streak.depth);
      }
    }

    // Advance stage shockwaves.
    for (const wave of shockwaves) {
      wave.depth += delta * wave.speed;
    }
    while (shockwaves.length && shockwaves[0].depth > 1.15) shockwaves.shift();

    if (transition) {
      const t = clamp01((now - transition.started) / transition.ms);
      if (transition.kind === "dive") {
        // Surge into hyper-warp, then plunge through the circular portal.
        surge = easeInOut(clamp01(t / 0.48));
        portal = easeIn(clamp01((t - 0.34) / 0.66));
      } else {
        // Emerging back out of the wormhole: portal contracts, warp slows down.
        portal = 1 - easeOut(clamp01(t / 0.62));
        surge = 1 - easeOut(clamp01((t - 0.25) / 0.75));
        presence = 1;
      }
      if (t >= 1) {
        const done = transition.done;
        transition = null;
        done();
      }
    }

    draw();
    frame = requestAnimationFrame(step);
  };

  const run = (): void => {
    if (running) return;
    running = true;
    last = 0;
    frame = requestAnimationFrame(step);
  };

  const onResize = (): void => {
    resize();
    if (!running) draw();
  };

  const transitionTo = (kind: "dive" | "unfold", ms: number): Promise<void> =>
    new Promise((resolve) => {
      if (options.reducedMotion()) {
        surge = kind === "dive" ? 1 : 0;
        portal = kind === "dive" ? 1 : 0;
        presence = 1;
        draw();
        resolve();
        return;
      }
      if (transition) transition.done();
      transition = { started: performance.now(), ms, done: resolve, kind };
      run();
    });

  return {
    start() {
      resize();
      window.addEventListener("resize", onResize);
      speed = WARP_SPEED.connecting;
      targetSpeed = WARP_SPEED.connecting;
      presence = 0;
      surge = 0;
      portal = 0;
      pace = targetPace = 1;
      shockwaves.length = 0;
      if (options.reducedMotion()) {
        presence = 1;
        draw();
        return;
      }
      run();
    },
    stage(stage) {
      targetSpeed = WARP_SPEED[stage];
      targetPace = stage === "busy" ? 0.28 : 1;
      if (stage !== "busy") {
        shockwaves.push({
          depth: 0.02,
          speed: stage === "visible" ? 1.45 : 1.05,
          strength: stage === "visible" ? 1.35 : 0.9,
        });
      }
      if (!running) {
        speed = targetSpeed;
        draw();
      }
    },
    dive() {
      return transitionTo("dive", DIVE_MS);
    },
    unfold() {
      surge = 1;
      portal = 1;
      presence = 1;
      speed = targetSpeed = WARP_SPEED.visible;
      if (!running) {
        resize();
        window.addEventListener("resize", onResize);
      }
      draw();
      return transitionTo("unfold", UNFOLD_MS).then(() => {
        targetSpeed = WARP_SPEED.connecting;
      });
    },
    stop() {
      running = false;
      cancelAnimationFrame(frame);
      window.removeEventListener("resize", onResize);
      if (transition) {
        const done = transition.done;
        transition = null;
        done();
      }
    },
  };
}
