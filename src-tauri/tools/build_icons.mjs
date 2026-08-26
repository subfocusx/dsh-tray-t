// Rebuild a clean multi-size DeepSeek whale icon set (icon.png + icon.ico)
// from the embedded WHALE_ICON RGBA (src/whale_icon.rs, 32x32 transparent).
//
// The bundle icons (icons/icon.png, icons/icon.ico) had devolved to a black
// placeholder; this regenerates them from the same known-good whale bitmap the
// tray already uses and scales it (box-average) to the conventional sizes.
//
// Usage: node tools/build_icons.mjs
import { readFileSync, writeFileSync } from "node:fs";
import zlib from "node:zlib";
import { pathToFileURL } from "node:url";

const SRC_RS = "src/whale_icon.rs";
const OUT_DIR = "icons/";
export const SIZES = [16, 24, 32, 48, 64, 128, 256];

export function extractWhale(txt) {
  const wm = txt.match(/WHALE_ICON_W: u32 = (\d+)/);
  const hm = txt.match(/WHALE_ICON_H: u32 = (\d+)/);
  const body = txt.slice(txt.indexOf("WHALE_ICON:"));
  const arr = body.match(/=\s*&\[([\s\S]*?)\]\s*;/)[1];
  const nums = arr.match(/\d+/g).map(Number);
  const w = Number(wm[1]), h = Number(hm[1]);
  if (nums.length !== w * h * 4) throw new Error(`rgba len mismatch: ${nums.length} vs ${w * h * 4}`);
  return { w, h, rgba: Uint8Array.from(nums) };
}

export function crc32(buf) {
  let crc = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    crc ^= buf[i];
    for (let k = 0; k < 8; k++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  }
  return (crc ^ 0xffffffff) >>> 0;
}

export function chunk(type, data) {
  const full = Buffer.concat([Buffer.from(type, "ascii"), Buffer.from(data)]);
  const out = Buffer.alloc(12 + data.length);
  out.writeUInt32BE(data.length, 0);
  out.write(type, 4, "ascii");
  Buffer.from(data).copy(out, 8);
  out.writeUInt32BE(crc32(full), 8 + data.length);
  return out;
}

export function encodePng(rgba, w, h) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr[8] = 8; ihdr[9] = 6; ihdr[10] = 0; ihdr[11] = 0; ihdr[12] = 0; // color type 6 (RGBA), 8-bit
  const stride = w * 4;
  const raw = Buffer.alloc(h * (stride + 1));
  for (let y = 0; y < h; y++) {
    raw[y * (stride + 1)] = 0; // filter: None
    Buffer.from(rgba.subarray(y * stride, (y + 1) * stride)).copy(raw, y * (stride + 1) + 1);
  }
  const idat = zlib.deflateSync(Uint8Array.from(raw), 9);
  return Buffer.concat([sig, chunk("IHDR", ihdr), chunk("IDAT", idat), chunk("IEND", Buffer.alloc(0))]);
}

// Nearest-neighbour scale to stay crisp; the 32px whale is small, so a simple
// nearest upscale is fine and avoids any smearing of the alpha edge.
export function scaleNearest(src, sw, sh, dw, dh) {
  const out = new Uint8Array(dw * dh * 4);
  for (let py = 0; py < dh; py++) {
    const sy = Math.min(sh - 1, Math.floor(py * sh / dh));
    for (let px = 0; px < dw; px++) {
      const sx = Math.min(sw - 1, Math.floor(px * sw / dw));
      const si = (sy * sw + sx) * 4, di = (py * dw + px) * 4;
      out[di] = src[si]; out[di + 1] = src[si + 1]; out[di + 2] = src[si + 2]; out[di + 3] = src[si + 3];
    }
  }
  return out;
}

// .ico with PNG-compressed entries (Windows Vista+ accepts PNG payloads in ICO
// at any size) — avoids hand-writing the BGRA + AND-mask BMP layout.
export function encodeIco(entries) {
  const header = 6, dirEntry = 16;
  let off = header + entries.length * dirEntry;
  for (const e of entries) {
    e.offset = off;
    off += e.data.length;
  }
  const out = Buffer.alloc(off);
  out.writeUInt16LE(0, 0);
  out.writeUInt16LE(1, 2);
  out.writeUInt16LE(entries.length, 4);
  for (let i = 0; i < entries.length; i++) {
    const e = entries[i], base = 6 + i * dirEntry;
    out[base] = e.size >= 256 ? 0 : e.size;
    out[base + 1] = e.size >= 256 ? 0 : e.size;
    out[base + 2] = 0; out[base + 3] = 0;
    out.writeUInt16LE(1, base + 4);
    out.writeUInt16LE(32, base + 6);
    out.writeUInt32LE(e.data.length, base + 8);
    out.writeUInt32LE(e.offset, base + 12);
    Buffer.from(e.data).copy(out, e.offset);
  }
  return out;
}

export function main() {
  const txt = readFileSync(SRC_RS, "utf8");
  const { w, h, rgba } = extractWhale(txt);
  console.log(`whale ${w}x${h} rgba=${rgba.length}`);

  const entries = SIZES.map((s) => {
    const data = s === w ? rgba : scaleNearest(rgba, w, h, s, s);
    return { size: s, data: encodePng(data, s, s) };
  });

  const pngPath = OUT_DIR + "icon.png";
  writeFileSync(pngPath, encodePng(scaleNearest(rgba, w, h, 256, 256), 256, 256));
  console.log("wrote " + pngPath);

  // Decode-back sanity: recompute stats of a fixed size (32) to confirm the
  // generated file round-trips (opaque/nonBlack should match the source whale).
  // (Verification is external; here we just report bytes.)
  const ico = encodeIco(entries);
  const icoPath = OUT_DIR + "icon.ico";
  writeFileSync(icoPath, ico);
  console.log("wrote " + icoPath + " (" + ico.length + " B, sizes=" + SIZES.join("/") + ")");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
