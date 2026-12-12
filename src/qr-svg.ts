/**
 * Minimal ISO/IEC 18004 QR Code SVG renderer (Byte mode, EC Level M, Versions 1–6).
 *
 * Used to render Steam's public QR sign-in challenge URL (`https://s.team/q/...`)
 * directly inside Orivo without adding a third-party runtime dependency.
 */

interface QrVersionSpec {
  version: number;
  size: number;
  blocks: number;
  dataPerBlock: number;
  ecPerBlock: number;
  alignment: readonly number[];
}

// ISO/IEC 18004 Table 9 (EC level M) and Annex E (alignment pattern centers).
const VERSION_SPECS: readonly QrVersionSpec[] = [
  { version: 1, size: 21, blocks: 1, dataPerBlock: 16, ecPerBlock: 10, alignment: [] },
  { version: 2, size: 25, blocks: 1, dataPerBlock: 28, ecPerBlock: 16, alignment: [6, 18] },
  { version: 3, size: 29, blocks: 1, dataPerBlock: 44, ecPerBlock: 26, alignment: [6, 22] },
  { version: 4, size: 33, blocks: 2, dataPerBlock: 32, ecPerBlock: 18, alignment: [6, 26] },
  { version: 5, size: 37, blocks: 2, dataPerBlock: 43, ecPerBlock: 24, alignment: [6, 30] },
  { version: 6, size: 41, blocks: 4, dataPerBlock: 27, ecPerBlock: 16, alignment: [6, 34] },
];

// GF(256) with primitive polynomial x^8 + x^4 + x^3 + x^2 + 1 (0x11d).
const GF_EXP = new Uint8Array(512);
const GF_LOG = new Uint8Array(256);
{
  let value = 1;
  for (let i = 0; i < 255; i++) {
    GF_EXP[i] = value;
    GF_LOG[value] = i;
    value <<= 1;
    if (value & 0x100) value ^= 0x11d;
  }
  for (let i = 255; i < 512; i++) {
    GF_EXP[i] = GF_EXP[i - 255];
  }
}

function gfMul(a: number, b: number): number {
  if (a === 0 || b === 0) return 0;
  return GF_EXP[GF_LOG[a] + GF_LOG[b]];
}

function rsGenerator(degree: number): Uint8Array {
  let poly = new Uint8Array([1]);
  for (let i = 0; i < degree; i++) {
    const next = new Uint8Array(poly.length + 1);
    const factor = GF_EXP[i];
    for (let j = 0; j < poly.length; j++) {
      next[j] ^= poly[j];
      next[j + 1] ^= gfMul(poly[j], factor);
    }
    poly = next;
  }
  return poly;
}

function rsComputeEc(data: Uint8Array, ecCount: number): Uint8Array {
  const gen = rsGenerator(ecCount);
  const remainder = new Uint8Array(ecCount);
  for (let i = 0; i < data.length; i++) {
    const factor = data[i] ^ remainder[0];
    remainder.copyWithin(0, 1);
    remainder[ecCount - 1] = 0;
    if (factor !== 0) {
      for (let j = 0; j < ecCount; j++) {
        remainder[j] ^= gfMul(gen[j + 1], factor);
      }
    }
  }
  return remainder;
}

function encodeDataCodewords(bytes: Uint8Array, totalDataCodewords: number): Uint8Array {
  const bits: number[] = [];
  const pushBits = (value: number, width: number): void => {
    for (let i = width - 1; i >= 0; i--) {
      bits.push((value >>> i) & 1);
    }
  };
  // Byte mode indicator (0100) + 8-bit character count (Versions 1–9).
  pushBits(0b0100, 4);
  pushBits(bytes.length, 8);
  for (const byte of bytes) {
    pushBits(byte, 8);
  }
  const capacityBits = totalDataCodewords * 8;
  const terminator = Math.min(4, capacityBits - bits.length);
  pushBits(0, terminator);
  while (bits.length % 8 !== 0) {
    bits.push(0);
  }

  const out = new Uint8Array(totalDataCodewords);
  let byteIdx = 0;
  for (let i = 0; i < bits.length; i += 8) {
    let byte = 0;
    for (let b = 0; b < 8; b++) {
      byte = (byte << 1) | bits[i + b];
    }
    out[byteIdx++] = byte;
  }
  const padBytes = [0xec, 0x11];
  let padIdx = 0;
  while (byteIdx < totalDataCodewords) {
    out[byteIdx++] = padBytes[padIdx & 1];
    padIdx++;
  }
  return out;
}

function interleaveCodewords(spec: QrVersionSpec, data: Uint8Array): Uint8Array {
  const dataBlocks: Uint8Array[] = [];
  const ecBlocks: Uint8Array[] = [];
  for (let b = 0; b < spec.blocks; b++) {
    const slice = data.subarray(b * spec.dataPerBlock, (b + 1) * spec.dataPerBlock);
    dataBlocks.push(slice);
    ecBlocks.push(rsComputeEc(slice, spec.ecPerBlock));
  }
  const total = spec.blocks * (spec.dataPerBlock + spec.ecPerBlock);
  const result = new Uint8Array(total);
  let pos = 0;
  for (let i = 0; i < spec.dataPerBlock; i++) {
    for (let b = 0; b < spec.blocks; b++) {
      result[pos++] = dataBlocks[b][i];
    }
  }
  for (let i = 0; i < spec.ecPerBlock; i++) {
    for (let b = 0; b < spec.blocks; b++) {
      result[pos++] = ecBlocks[b][i];
    }
  }
  return result;
}

function formatBitsForMask(mask: number): number {
  // EC level M = 0b00, 3-bit mask -> 5-bit format payload.
  const payload = mask & 0x07;
  let rem = payload << 10;
  for (let bit = 14; bit >= 10; bit--) {
    if ((rem >>> bit) & 1) {
      rem ^= 0x537 << (bit - 10);
    }
  }
  return ((payload << 10) | rem) ^ 0x5412;
}

function maskMatches(mask: number, row: number, col: number): boolean {
  switch (mask) {
    case 0: return (row + col) % 2 === 0;
    case 1: return row % 2 === 0;
    case 2: return col % 3 === 0;
    case 3: return (row + col) % 3 === 0;
    case 4: return (Math.floor(row / 2) + Math.floor(col / 3)) % 2 === 0;
    case 5: return ((row * col) % 2) + ((row * col) % 3) === 0;
    case 6: return (((row * col) % 2) + ((row * col) % 3)) % 2 === 0;
    case 7: return (((row + col) % 2) + ((row * col) % 3)) % 2 === 0;
    default: return false;
  }
}

function penaltyScore(grid: Uint8Array, size: number): number {
  let score = 0;
  const at = (r: number, c: number): number => grid[r * size + c];

  // Rule 1: runs of 5+ identical modules horizontally and vertically.
  for (let r = 0; r < size; r++) {
    let hRun = 1;
    let vRun = 1;
    for (let c = 1; c < size; c++) {
      if (at(r, c) === at(r, c - 1)) hRun++;
      else {
        if (hRun >= 5) score += 3 + (hRun - 5);
        hRun = 1;
      }
      if (at(c, r) === at(c - 1, r)) vRun++;
      else {
        if (vRun >= 5) score += 3 + (vRun - 5);
        vRun = 1;
      }
    }
    if (hRun >= 5) score += 3 + (hRun - 5);
    if (vRun >= 5) score += 3 + (vRun - 5);
  }

  // Rule 2: 2x2 same-color blocks.
  for (let r = 0; r < size - 1; r++) {
    for (let c = 0; c < size - 1; c++) {
      const v = at(r, c);
      if (v === at(r, c + 1) && v === at(r + 1, c) && v === at(r + 1, c + 1)) {
        score += 3;
      }
    }
  }

  // Rule 4: dark module balance around 50%.
  let dark = 0;
  for (let i = 0; i < grid.length; i++) dark += grid[i];
  const percent = Math.floor((dark * 100) / grid.length);
  score += Math.floor(Math.abs(percent - 50) / 5) * 10;

  return score;
}

export interface QrMatrix {
  size: number;
  modules: Uint8Array;
}

export function encodeQrMatrix(text: string): QrMatrix {
  const bytes = new TextEncoder().encode(text);
  // 2 bytes overhead (4-bit mode + 8-bit count + 4-bit terminator = 16 bits).
  const spec = VERSION_SPECS.find((candidate) => candidate.blocks * candidate.dataPerBlock >= bytes.length + 2);
  if (!spec) {
    throw new Error(`QR payload too long (${bytes.length} bytes)`);
  }

  const totalData = spec.blocks * spec.dataPerBlock;
  const dataCodewords = encodeDataCodewords(bytes, totalData);
  const allCodewords = interleaveCodewords(spec, dataCodewords);

  const size = spec.size;
  const base = new Uint8Array(size * size);
  const fixed = new Uint8Array(size * size);
  const setFixed = (r: number, c: number, dark: boolean): void => {
    if (r < 0 || c < 0 || r >= size || c >= size) return;
    base[r * size + c] = dark ? 1 : 0;
    fixed[r * size + c] = 1;
  };

  // Finder patterns + 1-module white separators.
  const placeFinder = (top: number, left: number): void => {
    for (let dr = -1; dr <= 7; dr++) {
      for (let dc = -1; dc <= 7; dc++) {
        const inside = dr >= 0 && dr <= 6 && dc >= 0 && dc <= 6;
        const dark =
          inside &&
          (dr === 0 || dr === 6 || dc === 0 || dc === 6 || (dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4));
        setFixed(top + dr, left + dc, dark);
      }
    }
  };
  placeFinder(0, 0);
  placeFinder(0, size - 7);
  placeFinder(size - 7, 0);

  // Timing patterns.
  for (let i = 8; i < size - 8; i++) {
    setFixed(6, i, i % 2 === 0);
    setFixed(i, 6, i % 2 === 0);
  }

  // Alignment patterns (skip corners overlapping finder patterns).
  for (const r of spec.alignment) {
    for (const c of spec.alignment) {
      if (fixed[r * size + c]) continue;
      for (let dr = -2; dr <= 2; dr++) {
        for (let dc = -2; dc <= 2; dc++) {
          const dark = Math.max(Math.abs(dr), Math.abs(dc)) !== 1;
          setFixed(r + dr, c + dc, dark);
        }
      }
    }
  }

  // Reserve format info strips + dark module.
  for (let i = 0; i < 9; i++) {
    if (i !== 6) {
      setFixed(8, i, false);
      setFixed(i, 8, false);
    }
  }
  for (let i = size - 8; i < size; i++) {
    setFixed(8, i, false);
    setFixed(i, 8, false);
  }
  setFixed(size - 8, 8, true);

  // Place data bits in upward/downward 2-column zig-zag skipping column 6.
  const totalBits = allCodewords.length * 8;
  let bitIndex = 0;
  let upward = true;
  for (let right = size - 1; right >= 1; right -= 2) {
    if (right === 6) right = 5;
    for (let step = 0; step < size; step++) {
      const r = upward ? size - 1 - step : step;
      for (let offset = 0; offset < 2; offset++) {
        const c = right - offset;
        if (fixed[r * size + c]) continue;
        let bit = 0;
        if (bitIndex < totalBits) {
          bit = (allCodewords[bitIndex >>> 3] >>> (7 - (bitIndex & 7))) & 1;
        }
        base[r * size + c] = bit;
        bitIndex++;
      }
    }
    upward = !upward;
  }

  // Try all 8 masks and pick the lowest penalty.
  let bestGrid = base;
  let bestScore = Number.POSITIVE_INFINITY;
  for (let mask = 0; mask < 8; mask++) {
    const grid = base.slice();
    for (let r = 0; r < size; r++) {
      for (let c = 0; c < size; c++) {
        if (!fixed[r * size + c] && maskMatches(mask, r, c)) {
          grid[r * size + c] ^= 1;
        }
      }
    }

    // Write 15-bit format info around finders.
    const fmt = formatBitsForMask(mask);
    for (let i = 0; i < 6; i++) grid[8 * size + i] = (fmt >>> (14 - i)) & 1;
    grid[8 * size + 7] = (fmt >>> 8) & 1;
    grid[8 * size + 8] = (fmt >>> 7) & 1;
    grid[7 * size + 8] = (fmt >>> 6) & 1;
    for (let i = 0; i < 6; i++) grid[(5 - i) * size + 8] = (fmt >>> (5 - i)) & 1;

    for (let i = 0; i < 7; i++) grid[(size - 1 - i) * size + 8] = (fmt >>> (14 - i)) & 1;
    for (let i = 0; i < 8; i++) grid[8 * size + (size - 8 + i)] = (fmt >>> (7 - i)) & 1;

    const score = penaltyScore(grid, size);
    if (score < bestScore) {
      bestScore = score;
      bestGrid = grid;
    }
  }

  return { size, modules: bestGrid };
}

/**
 * Render `text` as a crisp, self-contained monochrome QR SVG with a 4-module
 * quiet zone so phone cameras lock on immediately.
 */
export function renderQrSvg(text: string, label: string): string {
  const { size, modules } = encodeQrMatrix(text);
  const quiet = 4;
  const viewBoxSize = size + quiet * 2;
  const commands: string[] = [];
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) {
      if (modules[r * size + c]) {
        commands.push(`M${c + quiet},${r + quiet}h1v1h-1z`);
      }
    }
  }
  const safeLabel = label
    .replaceAll("&", "&amp;")
    .replaceAll('"', "&quot;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;");
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${viewBoxSize} ${viewBoxSize}" role="img" aria-label="${safeLabel}" shape-rendering="crispEdges"><rect width="${viewBoxSize}" height="${viewBoxSize}" fill="#ffffff"/><path fill="#0b0c10" d="${commands.join("")}"/></svg>`;
}
