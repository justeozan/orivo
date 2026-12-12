import { describe, expect, it } from "vitest";
import { encodeQrMatrix, renderQrSvg } from "./qr-svg";

describe("QR SVG encoder", () => {
  it("encodes a Steam QR challenge URL into a Version 3 matrix with valid finders and timing", () => {
    const { size, modules } = encodeQrMatrix("https://s.team/q/1/9413575111121840937");
    expect(size).toBe(29);
    const at = (r: number, c: number) => modules[r * size + c];

    // Top-left 7x7 finder corners and 3x3 dark core.
    expect(at(0, 0)).toBe(1);
    expect(at(0, 6)).toBe(1);
    expect(at(6, 0)).toBe(1);
    expect(at(1, 1)).toBe(0);
    expect(at(3, 3)).toBe(1);

    // Top-right and bottom-left finder centers.
    expect(at(3, size - 4)).toBe(1);
    expect(at(size - 4, 3)).toBe(1);

    // Alternating timing pattern along row 6 and column 6.
    for (let i = 8; i < size - 8; i++) {
      expect(at(6, i)).toBe(i % 2 === 0 ? 1 : 0);
      expect(at(i, 6)).toBe(i % 2 === 0 ? 1 : 0);
    }

    // Mandatory dark module at (size - 8, 8).
    expect(at(size - 8, 8)).toBe(1);
  });

  it("scales up cleanly across multi-block versions and renders escaped SVG", () => {
    const longUrl = "https://s.team/q/1/" + "9".repeat(60);
    const { size } = encodeQrMatrix(longUrl);
    expect(size).toBe(37); // Version 5

    const svg = renderQrSvg("https://s.team/q/1/12345", 'Steam "QR" <login>');
    expect(svg).toContain('viewBox="0 0 33 33"');
    expect(svg).toContain('aria-label="Steam &quot;QR&quot; &lt;login&gt;"');
    expect(svg).toContain("<path fill=");
  });

  it("rejects payloads exceeding Version 6 capacity", () => {
    expect(() => encodeQrMatrix("x".repeat(120))).toThrow(/too long/i);
  });
});
