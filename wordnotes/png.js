// Shrinks a pasted Wordle board to a small PNG with a 16 color palette.
import { crc32 } from "./zip.js";

const MAX_WIDTH = 720;
const PALETTE_SIZE = 16;        // The most that fits in 4 bits per pixel
const MAX_COLORS = 20000;       // More than this is a photo, which a small palette would ruin
const MAX_ERROR = 8;            // Typical color error allowed, out of 255

// Returns { bytes, width, height }
export async function shrinkImage(blob) {
  const source = await createImageBitmap(blob);
  const scale = Math.min(1, MAX_WIDTH / source.width);
  const width = Math.max(1, Math.round(source.width * scale));
  const height = Math.max(1, Math.round(source.height * scale));

  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const context = canvas.getContext("2d", { willReadFrequently: true });
  context.fillStyle = "#fff";
  context.fillRect(0, 0, width, height);
  context.imageSmoothingQuality = "high";
  context.drawImage(source, 0, 0, width, height);
  source.close();

  const pixels = context.getImageData(0, 0, width, height).data;
  const bytes = await palettePng(pixels, width, height) ?? await fullColorPng(canvas);
  return { bytes, width, height };
}

async function fullColorPng(canvas) {
  const blob = await new Promise((resolve) => canvas.toBlob(resolve, "image/png"));
  return new Uint8Array(await blob.arrayBuffer());
}

async function palettePng(pixels, width, height) {
  if (!("CompressionStream" in window)) { return null; }

  const counts = new Map();
  for (let i = 0; i < pixels.length; i += 4) {
    const color = pixels[i] << 16 | pixels[i + 1] << 8 | pixels[i + 2];
    counts.set(color, (counts.get(color) ?? 0) + 1);
    if (counts.size > MAX_COLORS) { return null; }
  }

  const palette = choosePalette(counts);
  const indexOf = new Map();
  let error = 0;
  for (const [color, count] of counts) {
    let best = Infinity;
    palette.forEach((candidate, index) => {
      const difference = channels(color).reduce((sum, c, k) => sum + (c - channels(candidate)[k]) ** 2, 0);
      if (difference < best) { best = difference; indexOf.set(color, index); }
    });
    error += best * count;
  }
  if (Math.sqrt(error / (3 * width * height)) > MAX_ERROR) { return null; }

  // Each row starts with a filter byte, left at 0 for 'none'
  const rowSize = 1 + Math.ceil(width / 2);
  const rows = new Uint8Array(rowSize * height);
  for (let y = 0, i = 0; y < height; y++) {
    for (let x = 0; x < width; x++, i += 4) {
      const index = indexOf.get(pixels[i] << 16 | pixels[i + 1] << 8 | pixels[i + 2]);
      rows[y * rowSize + 1 + (x >> 1)] |= x % 2 ? index : index << 4;
    }
  }

  const header = new Uint8Array(13);
  new DataView(header.buffer).setUint32(0, width);
  new DataView(header.buffer).setUint32(4, height);
  header.set([4, 3, 0, 0, 0], 8);   // 4 bits per pixel, palette color

  return join([
    Uint8Array.of(0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A),
    chunk("IHDR", header),
    chunk("PLTE", Uint8Array.from(palette.flatMap(channels))),
    chunk("IDAT", await deflate(rows)),
    chunk("IEND", new Uint8Array()),
  ]);
}

// Median cut: keep splitting the group with the widest spread of color, then use the most common color in each.
function choosePalette(counts) {
  const groups = [describe([...counts.keys()], counts)];
  while (groups.length < PALETTE_SIZE) {
    groups.sort((a, b) => b.score - a.score);
    if (groups[0].score === 0) { break; }
    const { colors, channel } = groups.shift();
    colors.sort((a, b) => channels(a)[channel] - channels(b)[channel]);
    const middle = colors.length >> 1;
    groups.push(describe(colors.slice(0, middle), counts), describe(colors.slice(middle), counts));
  }
  return groups.map(({ colors }) => colors.reduce((a, b) => counts.get(b) > counts.get(a) ? b : a));
}

function describe(colors, counts) {
  const low = [255, 255, 255], high = [0, 0, 0];
  let total = 0;
  for (const color of colors) {
    channels(color).forEach((c, k) => { low[k] = Math.min(low[k], c); high[k] = Math.max(high[k], c); });
    total += counts.get(color);
  }
  const spread = high.map((c, k) => c - low[k]);
  const widest = Math.max(...spread);
  return { colors, channel: spread.indexOf(widest), score: widest * Math.sqrt(total) };
}

function channels(color) {
  return [color >> 16, color >> 8 & 0xFF, color & 0xFF];
}

async function deflate(bytes) {
  const stream = new Blob([bytes]).stream().pipeThrough(new CompressionStream("deflate"));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

function chunk(type, data) {
  const body = join([new TextEncoder().encode(type), data]);
  const bytes = new Uint8Array(body.length + 8);
  const view = new DataView(bytes.buffer);
  view.setUint32(0, data.length);
  bytes.set(body, 4);
  view.setUint32(body.length + 4, crc32(body));
  return bytes;
}

function join(parts) {
  const bytes = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) { bytes.set(part, at); at += part.length; }
  return bytes;
}
