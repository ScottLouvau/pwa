// The page's binary format, for storage and compact workbook exports. It's about a quarter the size of the paths as text.
//   page:   "WN", format version, number of images, images, number of lines, lines
//   image:  number of lines drawn before it, id, then x, y, width and height as 64-bit floats
//   line:   pause + 1 (0 if unknown), number of curves, start x and y, curves
//   curve:  x and y of its first handle, second handle, and end
// Points are in tenths, each measured from the point before it. A line starts from the end of the line before.
import { pathToIntegers, integersToPath } from "./ink.js";

const HEADER = [0x57, 0x4E, 1];

// images: [{ image, x, y, width, height, after }], where 'image' is its id and the rest is as in pageToSvg
// lines:  [{ d, t }, ...] in the order drawn
export function pageToBinary({ images, lines }) {
  const bytes = [...HEADER];
  writeCount(bytes, images.length);
  for (const { image, x, y, width, height, after } of images) {
    writeCount(bytes, after);
    writeCount(bytes, image);
    bytes.push(...new Uint8Array(new Float64Array([x, y, width, height]).buffer));
  }

  writeCount(bytes, lines.length);
  let x = 0, y = 0;
  for (const { d, t } of lines) {
    const [startX, startY, ...curves] = pathToIntegers(d);
    writeCount(bytes, t === undefined ? 0 : t + 1);
    writeCount(bytes, curves.length / 6);
    writeStep(bytes, startX - x);
    writeStep(bytes, startY - y);
    x = startX; y = startY;
    for (let i = 0; i < curves.length; i += 6) {
      // In a path, all three points are measured from the start of the curve
      const [x1, y1, x2, y2, x3, y3] = curves.slice(i, i + 6);
      for (const step of [x1, y1, x2 - x1, y2 - y1, x3 - x2, y3 - y2]) { writeStep(bytes, step); }
      x += x3; y += y3;
    }
  }
  return new Uint8Array(bytes);
}

// The reverse of pageToBinary
export function binaryToPage(bytes) {
  if (HEADER.some((byte, i) => bytes[i] !== byte)) { throw new Error("a page in it is damaged, or from a newer version"); }
  const from = { bytes, at: HEADER.length };

  const images = [];
  for (let left = readCount(from); left > 0; left--) {
    const after = readCount(from), image = readCount(from);
    const [x, y, width, height] = new Float64Array(Uint8Array.from({ length: 32 }, () => readByte(from)).buffer);
    images.push({ image, x, y, width, height, after });
  }

  const lines = [];
  let x = 0, y = 0;
  for (let left = readCount(from); left > 0; left--) {
    const pause = readCount(from);
    const curves = readCount(from);
    x += readStep(from);
    y += readStep(from);
    const numbers = [x, y];
    for (let i = 0; i < curves; i++) {
      const x1 = readStep(from), y1 = readStep(from);
      const x2 = x1 + readStep(from), y2 = y1 + readStep(from);
      const x3 = x2 + readStep(from), y3 = y2 + readStep(from);
      numbers.push(x1, y1, x2, y2, x3, y3);
      x += x3; y += y3;
    }
    lines.push({ d: integersToPath(numbers), t: pause ? pause - 1 : undefined });
  }
  if (from.at !== bytes.length) { throw new Error("a page in it is damaged"); }
  return { images, lines };
}

// Zero or more: 7 bits in each byte, lowest first. The top bit means there's another byte.
function writeCount(bytes, n) {
  while (n > 127) { bytes.push(n & 127 | 128); n >>>= 7; }
  bytes.push(n);
}

function readCount(from) {
  let n = 0, shift = 0, byte;
  do {
    byte = readByte(from);
    n |= (byte & 127) << shift;
    shift += 7;
  } while (byte & 128);
  return n >>> 0;
}

// One byte (0 to 191) for -96 to 95, or two (starting with 192 or more) for -8191 to 8191.
// Anything else is the unused two-byte value (192, 0) and then four bytes. Only a jump of most of a page needs that.
function writeStep(bytes, n) {
  if (n >= -96 && n < 96) {
    bytes.push(n + 96);
  } else if (Math.abs(n) < 8192) {
    bytes.push(192 | (n + 8192) >> 8, n & 255);
  } else {
    bytes.push(192, 0, n >> 24 & 255, n >> 16 & 255, n >> 8 & 255, n & 255);
  }
}

function readStep(from) {
  const first = readByte(from);
  if (first < 192) { return first - 96; }
  const n = ((first & 63) << 8 | readByte(from)) - 8192;
  if (n > -8192) { return n; }
  return readByte(from) << 24 | readByte(from) << 16 | readByte(from) << 8 | readByte(from);
}

function readByte(from) {
  if (from.at >= from.bytes.length) { throw new Error("a page in it is incomplete"); }
  return from.bytes[from.at++];
}
