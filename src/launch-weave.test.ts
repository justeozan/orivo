import { describe, expect, it, vi } from "vitest";
import { createLaunchWeave } from "./launch-weave";
import { STREAM_ANIMATIONS } from "./settings-model";

function mockCanvas(): { canvas: HTMLCanvasElement; ctx: Record<string, ReturnType<typeof vi.fn>> } {
  const gradient = { addColorStop: vi.fn() };
  const ctx: Record<string, ReturnType<typeof vi.fn>> = {
    setTransform: vi.fn(),
    clearRect: vi.fn(),
    save: vi.fn(),
    restore: vi.fn(),
    beginPath: vi.fn(),
    closePath: vi.fn(),
    moveTo: vi.fn(),
    lineTo: vi.fn(),
    arc: vi.fn(),
    ellipse: vi.fn(),
    stroke: vi.fn(),
    fill: vi.fn(),
    fillRect: vi.fn(),
    drawImage: vi.fn(),
    createLinearGradient: vi.fn(() => gradient),
    createRadialGradient: vi.fn(() => gradient),
  };
  const canvas = document.createElement("canvas");
  Object.defineProperty(canvas, "clientWidth", { value: 1280 });
  Object.defineProperty(canvas, "clientHeight", { value: 720 });
  canvas.getContext = vi.fn(() => ctx) as unknown as HTMLCanvasElement["getContext"];
  return { canvas, ctx };
}

describe("stream launch animations", () => {
  it.each(STREAM_ANIMATIONS)(
    "renders and completes dive/unfold cleanly in reduced motion for %s",
    async (style) => {
      const strings = mockCanvas();
      const seam = mockCanvas();
      const img = document.createElement("img");
      Object.defineProperty(img, "complete", { value: true });
      Object.defineProperty(img, "naturalWidth", { value: 1920 });
      Object.defineProperty(img, "naturalHeight", { value: 1080 });

      const weave = createLaunchWeave({
        strings: strings.canvas,
        seam: seam.canvas,
        reducedMotion: () => true,
        style,
        artImage: () => img,
      });

      weave.start();
      weave.stage("launching");
      await weave.dive();
      await weave.unfold();
      weave.stop();

      expect(strings.ctx.clearRect).toHaveBeenCalled();
      expect(seam.ctx.clearRect).toHaveBeenCalled();
      if (style === "water") {
        // Water mode refracts the background artwork through tile drawImage calls.
        expect(strings.ctx.drawImage).toHaveBeenCalled();
      }
    },
  );
});
