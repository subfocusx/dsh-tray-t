// Decode a PNG (color type 6 RGBA, bit depth 8) into a clean RGBA buffer with
// PNG scanline filters applied, then emit a Rust source file with the bytes as
// a `const` array literal. Also print a quick summary (opaque / non-black count).
//
// Usage: node png2rgba.mjs <input.png> <output.rs> <constName> <sizePx>
import { readFileSync, writeFileSync } from "node:fs";
import zlib from "node:zlib";
import { pathToFileURL } from "node:url";

export function paeth(a, b, c) {
  const p = a + b - c;
  const pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
  if (pa <= pb && pa <= pc) return a;
  if (pb <= pc) return b;
  return c;
}

export function unfilter(raw, w, h, bpp) {
  // raw already inflated; each scanline = 1 filter byte + w*bpp bytes
  const stride = w * bpp;
  const out = new Uint8Array(h * stride);
  let rp = 0;
  for (let y = 0; y < h; y++) {
    const ft = raw[rp++];
    const row = raw.subarray(rp, rp + stride);
    rp += stride;
    const prev = y === 0 ? null : out.subarray((y - 1) * stride, y * stride);
    const cur = out.subarray(y * stride, y * stride + stride);
    if (ft === 0) {
      cur.set(row);
    } else if (ft === 1) {
      for (let i = 0; i < stride; i++) {
        const a = i >= bpp ? cur[i - bpp] : 0;
        cur[i] = (row[i] + a) & 0xff;
      }
    } else if (ft === 2) {
      for (let i = 0; i < stride; i++) {
        const b = prev ? prev[i] : 0;
        cur[i] = (row[i] + b) & 0xff;
      }
    } else if (ft === 3) {
      for (let i = 0; i < stride; i++) {
        const a = i >= bpp ? cur[i - bpp] : 0;
        const b = prev ? prev[i] : 0;
        cur[i] = (row[i] + ((a + b) >> 1)) & 0xff;
      }
    } else if (ft === 4) {
      for (let i = 0; i < stride; i++) {
        const a = i >= bpp ? cur[i - bpp] : 0;
        const b = prev ? prev[i] : 0;
        const c = i >= bpp && prev ? prev[i - bpp] : 0;
        cur[i] = (row[i] + paeth(a, b, c)) & 0xff;
      }
    } else {
      throw new Error("unknown filter " + ft);
    }
  }
  return out;
}

export function parsePng(buf) {
  let p = 8;
  let ihdr = null;
  const idat = [];
  while (p < buf.length) {
    const len = buf.readUInt32BE(p);
    const type = buf.subarray(p + 4, p + 8).toString("ascii");
    const data = buf.subarray(p + 8, p + 8 + len);
    if (type === "IHDR") ihdr = { w: data.readUInt32BE(0), h: data.readUInt32BE(4), bit: data[8], ct: data[9] };
    else if (type === "IDAT") idat.push(Buffer.from(data));
    else if (type === "IEND") break;
    p += 12 + len;
  }
  if (!ihdr) throw new Error("no IHDR");
  if (ihdr.bit !== 8 || ihdr.ct !== 6) throw new Error("only RGBA 8-bit supported, got ct=" + ihdr.ct + " bit=" + ihdr.bit);
  return { ihdr, idat };
}

export function decodePngRgba(buf) {
  const { ihdr, idat } = parsePng(buf);
  let raw;
  try { raw = zlib.inflateSync(Uint8Array.from(Buffer.concat(idat))); }
  catch (e) { raw = zlib.decompressSync(Buffer.concat(idat)); }
  const rgba = unfilter(raw, ihdr.w, ihdr.h, 4);
  return { ihdr, rgba };
}

export function rgbaStats(rgba) {
  // Count stats
  let opaque = 0, nonBlack = 0, colored = 0, sum = 0;
  for (let i = 0; i < rgba.length; i += 4) {
    if (rgba[i + 3] > 0) opaque++;
    let maxv = Math.max(rgba[i], rgba[i + 1], rgba[i + 2]);
    if (rgba[i] !== 0 || rgba[i + 1] !== 0 || rgba[i + 2] !== 0) nonBlack++;
    if (maxv > 20 && (Math.max(rgba[i], rgba[i+1], rgba[i+2]) - Math.min(rgba[i], rgba[i+1], rgba[i+2])) > 30) colored++;
    sum += (rgba[i] + rgba[i + 1] + rgba[i + 2]) / 3;
  }
  return { opaque, nonBlack, colored, avgRGB: sum / (rgba.length / 4) };
}

export function renderRustConst(name, w, h, rgba, srcFile) {
  const lines = [];
  lines.push(`/// Auto-generated from ${srcFile.split(/[\\/]/).pop()} (${w}x${h}) by tools/png2rgba.mjs.`);
  lines.push(`/// Tray default icon — the full-color DeepSeek whale logo, raw RGBA.`);
  lines.push(`const ${name}_W: u32 = ${w};`);
  lines.push(`const ${name}_H: u32 = ${h};`);
  lines.push(`const ${name}: &[u8] = &[`);
  for (let i = 0; i < rgba.length; i += 12) {
    const chunk = Array.from(rgba.slice(i, i + 12)).join(',');
    lines.push(`  ${chunk},`);
  }
  lines.push(`];`);
  return lines.join("\n") + "\n";
}

export function main() {
  const src = process.argv[2], outRs = process.argv[3], name = process.argv[4];
  const want = parseInt(process.argv[5] || "0", 10);
  const b = readFileSync(src);
  const { ihdr, rgba } = decodePngRgba(b);
  const stats = rgbaStats(rgba);
  console.log(`decoded ${ihdr.w}x${ihdr.h} rgba=${rgba.length} opaque=${stats.opaque} nonBlack=${stats.nonBlack} colored=${stats.colored} avgRGB=${stats.avgRGB.toFixed(1)}`);
  if (want && want !== ihdr.w) throw new Error("resize not implemented; pass the exact-size png");
  writeFileSync(outRs, renderRustConst(name, ihdr.w, ihdr.h, rgba, src));
  console.log("wrote " + outRs + " (" + rgba.length + " bytes)");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
