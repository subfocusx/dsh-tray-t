import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

export function classifyColor(r, g, b) {
  const max = Math.max(r, g, b), min = Math.min(r, g, b);
  if (max < 35) return "black";
  else if (min > 215) return "white";
  else if (b > r + 10 && b > g + 5 && b > 100) return "blue";
  else if (r > 140 && g > 100 && b < 90) return "red/amber";
  else if (max - min > 20) return "saturated";
  return "gray";
}

export function analyzeRgba(n, w = 256) {
  const cats = {};
  const samples = [];
  let bbox = [9999, 9999, -1, -1];
  for (let i = 0; i < n.length; i += 4) {
    if (n[i + 3] > 0) {
      const r = n[i], g = n[i + 1], b = n[i + 2];
      const c = classifyColor(r, g, b);
      cats[c] = (cats[c] || 0) + 1;
      if (samples.length < 14 && c !== "white") samples.push(c + ":" + [r, g, b].join(","));
      const px = (i / 4) % w, py = Math.floor(i / 4 / w);
      if (px < bbox[0]) bbox[0] = px;
      if (py < bbox[1]) bbox[1] = py;
      if (px > bbox[2]) bbox[2] = px;
      if (py > bbox[3]) bbox[3] = py;
    }
  }
  return { cats, samples, bbox };
}

export function main() {
  const s = readFileSync(process.argv[2], "utf8");
  const m = s.match(/&\[([\s\S]*?)\];/);
  const n = m[1].split(",").map((x) => parseInt(x.trim(), 10));
  const w = parseInt(process.argv[3] || "256", 10);
  const { cats, samples, bbox } = analyzeRgba(n, w);
  console.log("categories:", JSON.stringify(cats));
  console.log("bbox:", bbox.join(","));
  console.log("samples:", samples.join(" | "));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
