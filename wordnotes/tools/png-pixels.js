// Unpacks a PNG to 4 bytes per pixel, like getImageData in a browser. Returns { pixels, width, height }, or null for a kind it can't read.
import { inflateSync } from "node:zlib";

const CHANNELS = { 2: 3, 3: 1, 6: 4 };    // Color, palette, and color with transparency

export function pngPixels(bytes) {
  const file = Buffer.from(bytes);
  const data = [];
  let header, palette;
  for (let at = 8; at < file.length;) {
    const length = file.readUInt32BE(at), type = file.toString("latin1", at + 4, at + 8), body = file.subarray(at + 8, at + 8 + length);
    if (type === "IHDR") { header = body; }
    if (type === "PLTE") { palette = body; }
    if (type === "IDAT") { data.push(body); }
    at += length + 12;
  }

  const width = header.readUInt32BE(0), height = header.readUInt32BE(4);
  const [bits, color, , , interlaced] = header.subarray(8);
  const channels = CHANNELS[color];
  if (!channels || interlaced || !(bits === 8 || (color === 3 && bits < 8))) { return null; }

  const raw = inflateSync(Buffer.concat(data));
  const rowSize = Math.ceil(width * channels * bits / 8);
  const pixels = new Uint8Array(width * height * 4).fill(255);
  let above = new Uint8Array(rowSize);
  for (let y = 0; y < height; y++) {
    const start = y * (rowSize + 1);
    const row = unfilter(raw[start], raw.subarray(start + 1, start + 1 + rowSize), above, channels);
    for (let x = 0; x < width; x++) {
      const at = (y * width + x) * 4;
      if (color === 3) {
        const index = row[x * bits >> 3] >> (8 - bits - x * bits % 8) & (1 << bits) - 1;
        pixels.set(palette.subarray(index * 3, index * 3 + 3), at);
      } else {
        pixels.set(row.subarray(x * channels, (x + 1) * channels), at);
      }
    }
    above = row;
  }
  return { pixels, width, height };
}

// Each row is stored as the difference from the pixels to the left and above
function unfilter(filter, row, above, size) {
  const out = new Uint8Array(row.length);
  for (let i = 0; i < row.length; i++) {
    const left = i < size ? 0 : out[i - size], up = above[i];
    let guess = 0;
    if (filter === 1) { guess = left; }
    if (filter === 2) { guess = up; }
    if (filter === 3) { guess = left + up >> 1; }
    if (filter === 4) { guess = paeth(left, up, i < size ? 0 : above[i - size]); }
    out[i] = row[i] + guess;
  }
  return out;
}

function paeth(left, up, corner) {
  const a = Math.abs(up - corner), b = Math.abs(left - corner), c = Math.abs(left + up - 2 * corner);
  return a <= b && a <= c ? left : b <= c ? up : corner;
}
