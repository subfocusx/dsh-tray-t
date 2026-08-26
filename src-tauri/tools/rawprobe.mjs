import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

export function analyzeRaw(b, w, h = w) {
  let minx = w, maxx = -1, miny = h, maxy = -1, opaque = 0, nonBlack = 0, colored = 0;
  let rsum = 0, gsum = 0, bsum = 0;
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const i = (y * w + x) * 4; const a = b[i + 3];
    if (a > 10) {
      opaque++;
      if (x < minx) minx = x; if (x > maxx) maxx = x; if (y < miny) miny = y; if (y > maxy) maxy = y;
      const r = b[i], g = b[i + 1], bl = b[i + 2];
      rsum += r; gsum += g; bsum += bl;
      if (r > 40 || g > 40 || bl > 40) nonBlack++;
      if (Math.abs(r - g) > 30 || Math.abs(g - bl) > 30) colored++;
    }
  }
  return {
    bbox: [minx, maxx, miny, maxy],
    opaque, nonBlack, colored,
    avgRGB: opaque ? [Math.round(rsum / opaque), Math.round(gsum / opaque), Math.round(bsum / opaque)] : null,
  };
}

export function main() {
  const path = process.argv[2] || "dsh-icon.raw";
  const w = parseInt(process.argv[3] || "64", 10);
  const h = w;
  const b = readFileSync(path);
  const { bbox, opaque, nonBlack, colored, avgRGB } = analyzeRaw(b, w, h);
  console.log("path", path, "size", w + "x" + h, "opaque", opaque, "nonBlack", nonBlack, "colored", colored, "bbox", bbox[0] + ".." + bbox[1] + " x " + bbox[2] + ".." + bbox[3]);
  if (opaque) console.log("avgRGB", avgRGB[0], avgRGB[1], avgRGB[2]);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
