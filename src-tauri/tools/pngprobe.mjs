// Password: decode a PNG fully (no external crates, uses built-in zlib) and
// report dims/color-type + dump RGBA into a Rust array literal. Read-only probe.
import { readFileSync, writeFileSync } from "node:fs";
import zlib from "node:zlib";
import { pathToFileURL } from "node:url";

export function parsePng(b) {
  let p = 8;
  const idat = [];
  let ihdr = null;
  while (p < b.length) {
    const len = b.readUInt32BE(p);
    const type = b.subarray(p + 4, p + 8).toString("ascii");
    const data = b.subarray(p + 8, p + 8 + len);
    if (type === "IHDR") ihdr = { w: data.readUInt32BE(0), h: data.readUInt32BE(4), bit: data[8], ct: data[9] };
    else if (type === "IDAT") idat.push(Buffer.from(data));
    else if (type === "IEND") break;
    p += 12 + len;
  }
  return { ihdr, idat };
}

export function inflateIdat(idat) {
  try {
    return zlib.inflateSync(Uint8Array.from(Buffer.concat(idat)));
  } catch (e1) {
    try {
      return zlib.decompressSync(Buffer.concat(idat));
    } catch (e2) {
      throw new Error("inflate failed " + e1.message + " / " + e2.message);
    }
  }
}

export function main() {
  const src = process.argv[2] || "src-tauri/icons/icon.png";
  const outRaw = process.argv[3] || "";
  const b = readFileSync(src);
  const { ihdr, idat } = parsePng(b);
  if (!ihdr) { console.log("no IHDR"); process.exit(1); }
  const { w, h, bit, ct } = ihdr;
  const raw = inflateIdat(idat);
  console.log("size", w + "x" + h, "biteDepth", bit, "colorType", ct, "compressed", raw.length, "bytes");
  if (ct === 6) {
    // RGBA truecolor
    console.log("first 12 RGBA:", Array.from(raw.slice(0, 12)).join(","));
  }
  if (outRaw) writeFileSync(outRaw, Buffer.from(raw));
  console.log("DONE");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
