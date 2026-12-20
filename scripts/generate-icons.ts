import { mkdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

const OUT_DIR = resolve(process.cwd(), "src-tauri", "icons");
mkdirSync(OUT_DIR, { recursive: true });

// CRC32 table for PNG chunks
const crcTable = new Uint32Array(256);
for (let i = 0; i < 256; i++) {
  let c = i;
  for (let k = 0; k < 8; k++) {
    c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  crcTable[i] = c >>> 0;
}

function crc32(buf: Uint8Array): number {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c = crcTable[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function writeU32BE(out: Uint8Array, offset: number, val: number): void {
  out[offset] = (val >>> 24) & 0xff;
  out[offset + 1] = (val >>> 16) & 0xff;
  out[offset + 2] = (val >>> 8) & 0xff;
  out[offset + 3] = val & 0xff;
}

function writeU32LE(out: Uint8Array, offset: number, val: number): void {
  out[offset] = val & 0xff;
  out[offset + 1] = (val >>> 8) & 0xff;
  out[offset + 2] = (val >>> 16) & 0xff;
  out[offset + 3] = (val >>> 24) & 0xff;
}

function writeU16LE(out: Uint8Array, offset: number, val: number): void {
  out[offset] = val & 0xff;
  out[offset + 1] = (val >>> 8) & 0xff;
}

function makeChunk(type: string, data: Uint8Array): Uint8Array {
  const chunk = new Uint8Array(12 + data.length);
  writeU32BE(chunk, 0, data.length);
  for (let i = 0; i < 4; i++) chunk[4 + i] = type.charCodeAt(i);
  chunk.set(data, 8);
  const crc = crc32(chunk.subarray(4, 8 + data.length));
  writeU32BE(chunk, 8 + data.length, crc);
  return chunk;
}

function encodePng(size: number, rgba: Uint8Array): Uint8Array {
  const sig = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = new Uint8Array(13);
  writeU32BE(ihdr, 0, size);
  writeU32BE(ihdr, 4, size);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0; // compression
  ihdr[11] = 0; // filter
  ihdr[12] = 0; // interlace

  const stride = size * 4;
  const raw = new Uint8Array(size * (stride + 1));
  for (let y = 0; y < size; y++) {
    raw[y * (stride + 1)] = 0; // filter none
    raw.set(rgba.subarray(y * stride, (y + 1) * stride), y * (stride + 1) + 1);
  }

  const compressed = Bun.deflateSync(raw, { level: 9 });
  const ihdrChunk = makeChunk("IHDR", ihdr);
  const idatChunk = makeChunk("IDAT", compressed);
  const iendChunk = makeChunk("IEND", new Uint8Array(0));

  const png = new Uint8Array(sig.length + ihdrChunk.length + idatChunk.length + iendChunk.length);
  let off = 0;
  png.set(sig, off);
  off += sig.length;
  png.set(ihdrChunk, off);
  off += ihdrChunk.length;
  png.set(idatChunk, off);
  off += idatChunk.length;
  png.set(iendChunk, off);
  return png;
}

type RGB = [number, number, number];

function clamp01(v: number): number {
  return v < 0 ? 0 : v > 1 ? 1 : v;
}

function sdRoundedBox(px: number, py: number, cx: number, cy: number, hw: number, hh: number, r: number): number {
  const dx = Math.abs(px - cx) - hw + r;
  const dy = Math.abs(py - cy) - hh + r;
  const out = Math.hypot(Math.max(dx, 0), Math.max(dy, 0));
  const inside = Math.min(Math.max(dx, dy), 0);
  return out + inside - r;
}

function blendPixel(buf: Uint8Array, idx: number, rgb: RGB, alpha: number): void {
  const a = clamp01(alpha);
  if (a <= 0) return;
  const dstA = buf[idx + 3] / 255;
  const outA = a + dstA * (1 - a);
  if (outA <= 0) return;
  buf[idx] = Math.round((rgb[0] * a + buf[idx] * dstA * (1 - a)) / outA);
  buf[idx + 1] = Math.round((rgb[1] * a + buf[idx + 1] * dstA * (1 - a)) / outA);
  buf[idx + 2] = Math.round((rgb[2] * a + buf[idx + 2] * dstA * (1 - a)) / outA);
  buf[idx + 3] = Math.round(outA * 255);
}

function renderIcon(size: number): Uint8Array {
  const rgba = new Uint8Array(size * size * 4);
  const s = size;
  const pad = s * 0.06;
  const half = s / 2 - pad;
  const radius = s * 0.22;
  const borderWidth = Math.max(1, s * 0.032);

  const bg: RGB = [20, 20, 24]; // #141418
  const bgTop: RGB = [28, 28, 35];
  const border: RGB = [72, 72, 86];
  const track: RGB = [42, 42, 50];

  const bars: Array<{ xCenter: number; fill: number; color: RGB }> = [
    { xCenter: 0.29, fill: 0.86, color: [52, 211, 153] }, // #34D399 emerald
    { xCenter: 0.50, fill: 0.56, color: [251, 191, 36] }, // #FBBF24 amber
    { xCenter: 0.71, fill: 0.72, color: [56, 189, 248] }, // #38BDF8 sky
  ];

  const barW = s * 0.14;
  const barH = s * 0.56;
  const barTop = (s - barH) / 2;
  const barR = barW * 0.34;

  for (let y = 0; y < s; y++) {
    for (let x = 0; x < s; x++) {
      const px = x + 0.5;
      const py = y + 0.5;
      const idx = (y * s + x) * 4;

      const d = sdRoundedBox(px, py, s / 2, s / 2, half, half, radius);
      const mask = clamp01(0.5 - d);
      if (mask <= 0) continue;

      const t = clamp01(y / s);
      const baseColor: RGB = [
        Math.round(bgTop[0] * (1 - t) + bg[0] * t),
        Math.round(bgTop[1] * (1 - t) + bg[1] * t),
        Math.round(bgTop[2] * (1 - t) + bg[2] * t),
      ];
      blendPixel(rgba, idx, baseColor, mask);

      // Subtle inner border
      const innerBorder = clamp01(0.5 - Math.abs(d + borderWidth * 0.5) + borderWidth * 0.5);
      if (innerBorder > 0 && d <= 0.5) {
        blendPixel(rgba, idx, border, innerBorder * mask * 0.72);
      }

      // Draw 3 vertical status bars
      for (const bar of bars) {
        const cx = s * bar.xCenter;
        const cy = barTop + barH / 2;
        const td = sdRoundedBox(px, py, cx, cy, barW / 2, barH / 2, barR);
        const tMask = clamp01(0.5 - td);
        if (tMask > 0) {
          blendPixel(rgba, idx, track, tMask * mask);

          const fillH = barH * bar.fill;
          const fillTop = barTop + (barH - fillH);
          const fcy = fillTop + fillH / 2;
          const fd = sdRoundedBox(px, py, cx, fcy, barW / 2, fillH / 2, Math.min(barR, fillH / 2));
          const fMask = clamp01(0.5 - fd) * tMask;
          if (fMask > 0) {
            blendPixel(rgba, idx, bar.color, fMask * mask);
          }
        }
      }
    }
  }

  return rgba;
}

function encodeIco(entries: Array<{ size: number; png: Uint8Array }>): Uint8Array {
  const headerSize = 6 + entries.length * 16;
  const totalSize = headerSize + entries.reduce((sum, e) => sum + e.png.length, 0);
  const ico = new Uint8Array(totalSize);

  writeU16LE(ico, 0, 0); // reserved
  writeU16LE(ico, 2, 1); // type ICO
  writeU16LE(ico, 4, entries.length);

  let dataOffset = headerSize;
  for (let i = 0; i < entries.length; i++) {
    const e = entries[i];
    const dir = 6 + i * 16;
    ico[dir] = e.size >= 256 ? 0 : e.size;
    ico[dir + 1] = e.size >= 256 ? 0 : e.size;
    ico[dir + 2] = 0;
    ico[dir + 3] = 0;
    writeU16LE(ico, dir + 4, 1); // color planes
    writeU16LE(ico, dir + 6, 32); // bpp
    writeU32LE(ico, dir + 8, e.png.length);
    writeU32LE(ico, dir + 12, dataOffset);

    ico.set(e.png, dataOffset);
    dataOffset += e.png.length;
  }

  return ico;
}

const sizes = [16, 32, 48, 128, 256];
const pngBySize = new Map<number, Uint8Array>();

for (const sz of sizes) {
  pngBySize.set(sz, encodePng(sz, renderIcon(sz)));
}

writeFileSync(resolve(OUT_DIR, "32x32.png"), pngBySize.get(32)!);
writeFileSync(resolve(OUT_DIR, "128x128.png"), pngBySize.get(128)!);
writeFileSync(resolve(OUT_DIR, "128x128@2x.png"), pngBySize.get(256)!);
writeFileSync(resolve(OUT_DIR, "icon.png"), pngBySize.get(256)!);

const ico = encodeIco([
  { size: 16, png: pngBySize.get(16)! },
  { size: 32, png: pngBySize.get(32)! },
  { size: 48, png: pngBySize.get(48)! },
  { size: 128, png: pngBySize.get(128)! },
  { size: 256, png: pngBySize.get(256)! },
]);
writeFileSync(resolve(OUT_DIR, "icon.ico"), ico);

console.log(`Generated icons in ${OUT_DIR}`);
