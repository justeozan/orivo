/* ---------------------------------------------------------------------------
   Top-down water surface behind a stream's splash.

   Turns the game's background artwork into a liquid surface seen from above:
   gentle ambient swells and expanding concentric ripples refract the image
   through Snell-like source offsets on a coarse GPU-friendly tile grid,
   topped with overhead specular crest highlights and trough shadows. Each
   stream step drops a fresh ripple from the focal point; when the first frame
   arrives a plunge ripple expands and opens a dark liquid portal onto the
   stream. Returning parts the surface back to calm.

   Pure 2D canvas drawing (`drawImage` works on any loaded `<img>` without
   CORS tainting), capped at 1.5x pixel ratio on the background surface to
   stay light on CPU and GPU. When motion is reduced, a single calm frame is
   drawn and dive/unfold step cleanly to or from black.
   --------------------------------------------------------------------------- */

import type { LaunchWeave, LaunchWeaveOptions, WeaveStage } from "./launch-weave";

const COLS = 28;
const ROWS = 16;
const DIVE_MS = 1_050;
const UNFOLD_MS = 1_100;

/** Ripple energy per stream stage: calm while searching, livelier as the stream nears. */
const STAGE_ENERGY: Record<WeaveStage, number> = {
  connecting: 0.72,
  busy: 0.35,
  closing: 0.9,
  launching: 1.05,
  handshake: 1.28,
  visible: 1.45,
};

interface Ripple {
  /** Origin in normalised screen coordinates [0, 1]. */
  nx: number;
  ny: number;
  /** Clock time (seconds) when the drop hit the surface. */
  started: number;
  /** Radial expansion speed in screen-diagonal fraction per second. */
  speed: number;
  /** Wave amplitude (gradient scale). */
  amp: number;
  /** Spatial frequency in radians per normalised diagonal unit. */
  freq: number;
  /** Gaussian ring half-width in normalised diagonal units. */
  band: number;
  /** Total lifetime in seconds. */
  life: number;
}

interface Swell {
  kx: number;
  ky: number;
  speed: number;
  amp: number;
}

/** Three non-orthogonal ambient swells so the surface reads as organic liquid. */
const SWELLS: readonly Swell[] = [
  { kx: 11.5, ky: 4.2, speed: 1.25, amp: 0.16 },
  { kx: -6.8, ky: 13.4, speed: 1.05, amp: 0.13 },
  { kx: 4.1, ky: -16.2, speed: 1.55, amp: 0.09 },
];

function clamp01(value: number): number {
  return Math.max(0, Math.min(1, value));
}

function mix(a: number, b: number, t: number): number {
  return a + (b - a) * t;
}

function easeOut(t: number): number {
  const u = 1 - clamp01(t);
  return 1 - u * u * u;
}

function easeInOut(t: number): number {
  const x = clamp01(t);
  return x < 0.5 ? 4 * x * x * x : 1 - (-2 * x + 2) ** 3 / 2;
}

/**
 * Computes the `object-fit: cover` source crop in natural image pixels, zoomed
 * slightly (`zoom > 1`) so refracted UV offsets never hit the image edge.
 */
function coverCrop(
  imgW: number,
  imgH: number,
  viewW: number,
  viewH: number,
  zoom: number,
): { sx: number; sy: number; sw: number; sh: number } {
  const imgAspect = imgW / imgH;
  const viewAspect = viewW / viewH;
  let sw = imgW;
  let sh = imgH;
  if (imgAspect > viewAspect) {
    sw = imgH * viewAspect;
  } else {
    sh = imgW / viewAspect;
  }
  sw /= zoom;
  sh /= zoom;
  // Slightly bias focal point toward (0.52, 0.46) to match `.launch-splash__image`.
  const sx = (imgW - sw) * 0.52;
  const sy = (imgH - sh) * 0.46;
  return { sx, sy, sw, sh };
}

export function createLaunchWater(options: LaunchWeaveOptions): LaunchWeave {
  const { strings, seam } = options;
  const focalY = options.line ?? 0.46;
  const focalX = 0.54;
  const ripples: Ripple[] = [];

  let frame = 0;
  let running = false;
  let width = 0;
  let height = 0;
  let surfaceRatio = 1;
  let seamRatio = 1;
  let last = 0;
  let clock = 0;
  let nextAmbientDrop = 1.9;
  let presence = 0;
  let energy = STAGE_ENERGY.connecting;
  let targetEnergy = STAGE_ENERGY.connecting;
  let pace = 1;
  let targetPace = 1;
  /** 0 → 1 while plunging into the dark water portal; 1 → 0 when surfacing. */
  let surge = 0;
  let opening = 0;
  let transition: {
    from: number;
    to: number;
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
    const dpr = window.devicePixelRatio || 1;
    // Cap background water canvas at 1.5x to keep refraction feather-light on Retina.
    surfaceRatio = Math.min(1.5, dpr);
    seamRatio = Math.min(2, dpr);
    width = strings.clientWidth || window.innerWidth;
    height = strings.clientHeight || window.innerHeight;
    strings.width = Math.round(width * surfaceRatio);
    strings.height = Math.round(height * surfaceRatio);
    seam.width = Math.round(width * seamRatio);
    seam.height = Math.round(height * seamRatio);
  };

  const dropRipple = (
    nx: number,
    ny: number,
    amp: number,
    speed = 0.24,
    band = 0.085,
    freq = 44,
    life = 4.6,
  ): void => {
    ripples.push({ nx, ny, started: clock, speed, amp, freq, band, life });
    if (ripples.length > 7) ripples.shift();
  };

  const artReady = (): HTMLImageElement | null => {
    const img = options.artImage?.() ?? null;
    if (!img || !img.complete || img.naturalWidth <= 0 || img.naturalHeight <= 0) return null;
    return img;
  };

  /**
   * Evaluates the water surface gradient `(gx, gy)` at normalised position
   * `(u, v)` in [0, 1] x [0, 1], with aspect-corrected radial distances.
   */
  const surfaceGradient = (
    u: number,
    v: number,
    aspect: number,
    activeRipples: readonly {
      nx: number;
      ny: number;
      radius: number;
      amp: number;
      freq: number;
      band: number;
      invBand2: number;
      cutoff: number;
    }[],
  ): [number, number] => {
    let gx = 0;
    let gy = 0;
    const swellScale = 0.72 + energy * 0.28;
    for (let i = 0; i < SWELLS.length; i += 1) {
      const s = SWELLS[i];
      const phase = u * s.kx * aspect + v * s.ky - clock * s.speed;
      const d = Math.cos(phase) * s.amp * swellScale;
      gx += d * (s.kx / 14);
      gy += d * (s.ky / 14);
    }

    for (let i = 0; i < activeRipples.length; i += 1) {
      const rp = activeRipples[i];
      const dx = (u - rp.nx) * aspect;
      const dy = v - rp.ny;
      const dist = Math.hypot(dx, dy);
      if (dist < 0.0005) continue;
      const dr = dist - rp.radius;
      if (Math.abs(dr) > rp.cutoff) continue;
      const env = Math.exp(-dr * dr * rp.invBand2);
      // Analytical radial derivative of env * sin(dr * freq), scaled smoothly.
      const k = dr * rp.freq;
      const dHdr = env * rp.amp * (Math.cos(k) - Math.sin(k) * (dr * 2 * rp.invBand2 / rp.freq));
      const invDist = 1 / dist;
      gx += dx * invDist * dHdr;
      gy += dy * invDist * dHdr;
    }

    return [gx, gy];
  };

  const drawVeil = (context: CanvasRenderingContext2D): void => {
    // Matches `.launch-splash__veil` so the game's title/logo stays crisp over the water.
    const bottom = context.createLinearGradient(0, height, 0, height * 0.36);
    bottom.addColorStop(0, "rgba(11, 11, 13, 0.88)");
    bottom.addColorStop(0.48, "rgba(11, 11, 13, 0.48)");
    bottom.addColorStop(1, "rgba(11, 11, 13, 0)");
    context.fillStyle = bottom;
    context.fillRect(0, height * 0.36, width, height * 0.64);

    const left = context.createLinearGradient(0, 0, width * 0.56, 0);
    left.addColorStop(0, "rgba(11, 11, 13, 0.46)");
    left.addColorStop(1, "rgba(11, 11, 13, 0)");
    context.fillStyle = left;
    context.fillRect(0, 0, width * 0.56, height);
  };

  const drawWater = (context: CanvasRenderingContext2D): void => {
    context.setTransform(surfaceRatio, 0, 0, surfaceRatio, 0, 0);
    context.clearRect(0, 0, width, height);
    if (presence <= 0.005) return;

    const aspect = width / Math.max(1, height);
    const activeRipples = [];
    for (let i = 0; i < ripples.length; i += 1) {
      const rp = ripples[i];
      const age = clock - rp.started;
      if (age < 0 || age > rp.life) continue;
      const lifeT = age / rp.life;
      const fadeIn = Math.min(1, age * 4.5);
      const fadeOut = (1 - lifeT) * (1 - lifeT);
      const amp = rp.amp * fadeIn * fadeOut * (1 + surge * 0.55);
      if (amp <= 0.004) continue;
      const band = rp.band * (1 + lifeT * 0.55);
      activeRipples.push({
        nx: rp.nx,
        ny: rp.ny,
        radius: age * rp.speed,
        amp,
        freq: rp.freq,
        band,
        invBand2: 1 / (2 * band * band),
        cutoff: band * 2.9,
      });
    }

    const img = artReady();
    const cellW = width / COLS;
    const cellH = height / ROWS;
    const refractStrength = mix(16, 28, clamp01((energy - 0.35) / 1.1)) * (1 + surge * 0.45) * presence;

    context.save();
    context.globalAlpha = presence;

    if (img) {
      // Zoom slightly so refracted source windows never clamp at the image edges.
      const zoom = 1.07 + Math.min(0.05, clock * 0.003);
      const crop = coverCrop(img.naturalWidth, img.naturalHeight, width, height, zoom);
      const srcCellW = crop.sw / COLS;
      const srcCellH = crop.sh / ROWS;
      const srcPerPxX = crop.sw / Math.max(1, width);
      const srcPerPxY = crop.sh / Math.max(1, height);
      const maxSx = Math.max(0, img.naturalWidth - srcCellW);
      const maxSy = Math.max(0, img.naturalHeight - srcCellH);

      for (let iy = 0; iy < ROWS; iy += 1) {
        const v = (iy + 0.5) / ROWS;
        const dy = iy * cellH;
        const baseSy = crop.sy + iy * srcCellH;

        for (let ix = 0; ix < COLS; ix += 1) {
          const u = (ix + 0.5) / COLS;
          const dx = ix * cellW;
          const baseSx = crop.sx + ix * srcCellW;

          const [gx, gy] = surfaceGradient(u, v, aspect, activeRipples);
          const sx = Math.max(0, Math.min(maxSx, baseSx + gx * refractStrength * srcPerPxX));
          const sy = Math.max(0, Math.min(maxSy, baseSy + gy * refractStrength * srcPerPxY));

          context.drawImage(img, sx, sy, srcCellW, srcCellH, dx, dy, cellW + 0.8, cellH + 0.8);

          // Overhead specular reflection on wave crests & subtle depth in troughs.
          const light = gx * 0.42 - gy * 0.64;
          if (light > 0.18) {
            const spec = Math.min(0.24, (light - 0.18) * 0.36);
            context.fillStyle = `rgba(216, 236, 255, ${spec})`;
            context.fillRect(dx, dy, cellW + 0.6, cellH + 0.6);
          } else if (light < -0.22) {
            const shade = Math.min(0.22, (-light - 0.22) * 0.32);
            context.fillStyle = `rgba(6, 10, 24, ${shade})`;
            context.fillRect(dx, dy, cellW + 0.6, cellH + 0.6);
          }
        }
      }
    } else {
      // Graceful deep-water fallback when a game has no artwork yet.
      const base = context.createRadialGradient(
        width * focalX,
        height * focalY,
        0,
        width * focalX,
        height * focalY,
        Math.hypot(width, height) * 0.72,
      );
      base.addColorStop(0, "#151b2b");
      base.addColorStop(0.55, "#0d111b");
      base.addColorStop(1, "#08090e");
      context.fillStyle = base;
      context.fillRect(0, 0, width, height);
    }

    // Crisp specular water-ring glints along each expanding ripple crest.
    context.globalCompositeOperation = "lighter";
    for (let i = 0; i < activeRipples.length; i += 1) {
      const rp = activeRipples[i];
      const rx = rp.nx * width;
      const ry = rp.ny * height;
      const rPx = rp.radius * height;
      if (rPx < 4) continue;

      const alpha = Math.min(0.42, rp.amp * 0.44) * presence;
      // Upper-left lit crest catching overhead light.
      context.beginPath();
      context.arc(rx, ry, rPx, Math.PI * 0.92, Math.PI * 1.72);
      context.strokeStyle = `rgba(210, 234, 255, ${alpha})`;
      context.lineWidth = 1.6;
      context.stroke();

      // Secondary soft violet-blue reflection on the opposite crest.
      context.beginPath();
      context.arc(rx, ry, rPx * 0.96, -Math.PI * 0.08, Math.PI * 0.68);
      context.strokeStyle = `rgba(148, 134, 255, ${alpha * 0.65})`;
      context.lineWidth = 1.1;
      context.stroke();
    }

    context.globalCompositeOperation = "source-over";
    drawVeil(context);
    context.restore();
  };

  const drawSeam = (context: CanvasRenderingContext2D): void => {
    context.setTransform(seamRatio, 0, 0, seamRatio, 0, 0);
    context.clearRect(0, 0, width, height);
    if (opening <= 0.002) return;

    const cx = width * focalX;
    const cy = height * focalY;
    const maxCorner = Math.hypot(Math.max(cx, width - cx), Math.max(cy, height - cy)) + 16;

    if (options.reducedMotion()) {
      context.fillStyle = `rgba(0, 0, 0, ${clamp01(opening)})`;
      context.fillRect(0, 0, width, height);
      return;
    }

    const p = easeInOut(opening);
    const radius = maxCorner * p;

    // Dark liquid plunge filling radially to the black of Moonlight's window.
    context.beginPath();
    context.arc(cx, cy, radius, 0, Math.PI * 2);
    context.fillStyle = "#000000";
    context.fill();

    // Glistening water meniscus rim while the plunge opens or parts.
    const rimAlpha = Math.sin(clamp01(opening) * Math.PI);
    if (rimAlpha > 0.01 && radius > 2) {
      context.save();
      context.globalCompositeOperation = "lighter";
      const glow = context.createRadialGradient(
        cx,
        cy,
        Math.max(0, radius - 22),
        cx,
        cy,
        radius + 26,
      );
      glow.addColorStop(0, "rgba(125, 84, 244, 0)");
      glow.addColorStop(0.45, `rgba(124, 186, 255, ${0.42 * rimAlpha})`);
      glow.addColorStop(0.62, `rgba(226, 244, 255, ${0.58 * rimAlpha})`);
      glow.addColorStop(1, "rgba(79, 125, 255, 0)");
      context.fillStyle = glow;
      context.beginPath();
      context.arc(cx, cy, radius + 26, 0, Math.PI * 2);
      context.fill();
      context.restore();
    }
  };

  const render = (): void => {
    const [surfaceContext, seamContext] = contexts();
    if (surfaceContext) drawWater(surfaceContext);
    if (seamContext) drawSeam(seamContext);
  };

  const step = (now: number): void => {
    if (!running) return;
    const dt = last ? Math.min(0.05, (now - last) / 1000) : 0.016;
    last = now;
    pace += (targetPace - pace) * Math.min(1, dt * 4);
    clock += dt * pace;
    presence = Math.min(1, presence + dt * 2.4);
    energy += (targetEnergy - energy) * Math.min(1, dt * 2.8);

    // Gentle periodic ambient drops while waiting on the stream.
    if (!transition && clock >= nextAmbientDrop) {
      const jitterX = (Math.sin(clock * 2.1) * 0.14);
      const jitterY = (Math.cos(clock * 1.7) * 0.11);
      dropRipple(focalX + jitterX, focalY + jitterY, 0.42, 0.2, 0.08, 42, 4.4);
      nextAmbientDrop = clock + 2.3;
    }

    // Prune expired ripples.
    for (let i = ripples.length - 1; i >= 0; i -= 1) {
      if (clock - ripples[i].started > ripples[i].life) ripples.splice(i, 1);
    }

    if (transition) {
      const progress = clamp01((now - transition.started) / transition.ms);
      if (transition.kind === "dive") {
        surge = easeOut(clamp01(progress / 0.45));
        opening = progress <= 0.2 ? 0 : (progress - 0.2) / 0.8;
      } else {
        opening = progress >= 0.78 ? 0 : 1 - progress / 0.78;
        surge = 1 - easeOut(clamp01((progress - 0.15) / 0.85));
      }
      if (progress >= 1) {
        const finished = transition;
        transition = null;
        if (finished.kind === "dive") {
          surge = 1;
          opening = 1;
        } else {
          surge = 0;
          opening = 0;
        }
        finished.done();
      }
    }

    render();
    if (running) frame = window.requestAnimationFrame(step);
  };

  const onResize = (): void => {
    resize();
    if (!running) render();
  };

  return {
    start() {
      if (running) return;
      resize();
      window.addEventListener("resize", onResize);
      ripples.length = 0;
      clock = 0;
      nextAmbientDrop = 1.8;
      dropRipple(focalX, focalY, 0.65, 0.23, 0.09, 44, 4.8);
      if (options.reducedMotion()) {
        presence = 1;
        energy = targetEnergy;
        clock = 1.1;
        render();
        return;
      }
      running = true;
      last = 0;
      frame = window.requestAnimationFrame(step);
    },

    stage(next) {
      targetEnergy = STAGE_ENERGY[next];
      targetPace = next === "busy" ? 0.35 : 1;
      if (next !== "busy") {
        dropRipple(focalX, focalY, 0.92, 0.28, 0.085, 48, 4.4);
      }
      if (options.reducedMotion()) {
        energy = targetEnergy;
        render();
      }
    },

    dive() {
      targetEnergy = STAGE_ENERGY.visible;
      targetPace = 1;
      if (options.reducedMotion()) {
        opening = 1;
        render();
        return Promise.resolve();
      }
      dropRipple(focalX, focalY, 1.35, 0.38, 0.1, 40, 3.6);
      return new Promise((resolve) => {
        transition = {
          from: 0,
          to: 1,
          started: performance.now(),
          ms: DIVE_MS,
          done: resolve,
          kind: "dive",
        };
      });
    },

    unfold() {
      resize();
      if (options.reducedMotion()) {
        opening = 0;
        surge = 0;
        presence = 1;
        render();
        return Promise.resolve();
      }
      presence = 1;
      opening = 1;
      surge = 1;
      energy = STAGE_ENERGY.visible;
      targetEnergy = STAGE_ENERGY.connecting;
      targetPace = 1;
      ripples.length = 0;
      dropRipple(focalX, focalY, 1.0, 0.28, 0.095, 42, 4.4);
      render();
      if (!running) {
        running = true;
        last = 0;
        window.addEventListener("resize", onResize);
        frame = window.requestAnimationFrame(step);
      }
      return new Promise((resolve) => {
        transition = {
          from: 1,
          to: 0,
          started: performance.now(),
          ms: UNFOLD_MS,
          done: resolve,
          kind: "unfold",
        };
      });
    },

    stop() {
      running = false;
      if (frame) window.cancelAnimationFrame(frame);
      frame = 0;
      transition = null;
      window.removeEventListener("resize", onResize);
    },
  };
}
