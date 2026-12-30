// Unpacks a JPEG to 4 bytes per pixel, like pngPixels. Returns { pixels, width, height }, or null for a kind it can't read (progressive, or not YCbCr).

// Where each number in a block goes: the order is a zigzag from the top left corner
const ZIGZAG = [
  0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28,
  35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

// WAVES[8 * x + u]: how much wave u adds at pixel x
const WAVES = Float32Array.from({ length: 64 }, (_, i) => Math.cos((2 * (i >> 3) + 1) * (i & 7) * Math.PI / 16) * (i & 7 ? 0.5 : Math.SQRT1_2 / 2));

export function jpegPixels(bytes) {
  const file = Buffer.from(bytes);
  const scales = [], codes = new Map();    // Quantization tables, and Huffman tables by class and number
  let frame, restartEvery = 0;
  for (let at = 2; at < file.length;) {
    const marker = file[at + 1], length = file.readUInt16BE(at + 2), body = file.subarray(at + 4, at + 2 + length);
    at += 2 + length;
    if (marker === 0xDB) {
      for (let i = 0; i < body.length; i += 65) {
        if (body[i] > 15) { return null; }    // 16 bits per number
        scales[body[i]] = body.subarray(i + 1, i + 65);
      }
    } else if (marker === 0xC4) {
      for (let i = 0; i < body.length;) {
        const counts = body.subarray(i + 1, i + 17), total = counts.reduce((sum, count) => sum + count);
        codes.set(body[i], huffmanTable(counts, body.subarray(i + 17, i + 17 + total)));
        i += 17 + total;
      }
    } else if (marker === 0xDD) {
      restartEvery = body.readUInt16BE(0);
    } else if (marker === 0xC0 || marker === 0xC1) {
      frame = readFrame(body);
    } else if (marker === 0xDA) {
      if (!frame || body[0] !== 3) { return null; }
      frame.parts.forEach((part, i) => {
        part.dc = codes.get(body[2 + 2 * i] >> 4);
        part.ac = codes.get(16 | body[2 + 2 * i] & 15);
        part.scale = scales[part.scaleNumber];
      });
      readScan(file, at, frame, restartEvery);
      return toRgb(frame);
    } else if (marker > 0xC0 && marker < 0xD0) {
      return null;
    }
  }
  return null;
}

function readFrame(body) {
  if (body[0] !== 8 || body[5] !== 3) { return null; }
  const height = body.readUInt16BE(1), width = body.readUInt16BE(3);
  const parts = [0, 1, 2].map((i) => ({ across: body[7 + 3 * i] >> 4, down: body[7 + 3 * i] & 15, scaleNumber: body[8 + 3 * i] }));
  // The picture is a grid of units, each with one or more 8 x 8 blocks of brightness (Y) and of each color (Cb and Cr)
  const across = Math.max(...parts.map((part) => part.across)), down = Math.max(...parts.map((part) => part.down));
  const columns = Math.ceil(width / (8 * across)), rows = Math.ceil(height / (8 * down));
  for (const part of parts) {
    part.width = columns * part.across * 8;
    part.values = new Float32Array(part.width * rows * part.down * 8);
  }
  return { width, height, parts, across, down, columns, rows };
}

function readScan(file, start, { parts, columns, rows }, restartEvery) {
  const bits = { file, at: start, value: 0, left: 0 };
  const block = new Float32Array(64);
  const last = [0, 0, 0];
  for (let unit = 0; unit < columns * rows; unit++) {
    if (restartEvery && unit && unit % restartEvery === 0) {
      bits.left = 0;
      while (file[bits.at] !== 0xFF || file[bits.at + 1] < 0xD0 || file[bits.at + 1] > 0xD7) { bits.at++; }
      bits.at += 2;
      last.fill(0);
    }
    const column = unit % columns, row = Math.floor(unit / columns);
    parts.forEach((part, i) => {
      for (let y = 0; y < part.down; y++) {
        for (let x = 0; x < part.across; x++) {
          last[i] = readBlock(bits, part, last[i], block);
          drawBlock(block, part, (column * part.across + x) * 8, (row * part.down + y) * 8);
        }
      }
    });
  }
}

// The first number in a block is stored as the difference from the block before. Returns it for the next one.
function readBlock(bits, { dc, ac, scale }, last, block) {
  block.fill(0);
  const first = last + readSigned(bits, readCode(bits, dc));
  block[0] = first * scale[0];
  for (let i = 1; i < 64; i++) {
    const code = readCode(bits, ac), size = code & 15;
    if (!size && code !== 0xF0) { break; }    // The rest are 0
    i += code >> 4;
    if (size) { block[ZIGZAG[i]] = readSigned(bits, size) * scale[i]; }
  }
  return first;
}

const partway = new Float32Array(64);

function drawBlock(block, { values, width }, left, top) {
  for (let v = 0; v < 8; v++) {
    for (let x = 0; x < 8; x++) {
      let sum = 0;
      for (let u = 0; u < 8; u++) { sum += block[8 * v + u] * WAVES[8 * x + u]; }
      partway[8 * v + x] = sum;
    }
  }
  for (let y = 0; y < 8; y++) {
    for (let x = 0; x < 8; x++) {
      let sum = 128;
      for (let v = 0; v < 8; v++) { sum += partway[8 * v + x] * WAVES[8 * y + v]; }
      values[(top + y) * width + left + x] = sum;
    }
  }
}

function toRgb({ width, height, parts, across, down }) {
  const pixels = new Uint8ClampedArray(width * height * 4);
  for (let y = 0, at = 0; y < height; y++) {
    for (let x = 0; x < width; x++, at += 4) {
      const [light, blue, red] = parts.map((part) => part.values[Math.floor(y * part.down / down) * part.width + Math.floor(x * part.across / across)]);
      pixels[at] = light + 1.402 * (red - 128);
      pixels[at + 1] = light - 0.344136 * (blue - 128) - 0.714136 * (red - 128);
      pixels[at + 2] = light + 1.772 * (blue - 128);
      pixels[at + 3] = 255;
    }
  }
  return { pixels, width, height };
}

// ---- Bits ----

// Codes of each length are in counting order. Returns the first code, and where its value is, for each length.
function huffmanTable(counts, values) {
  const lengths = [];
  let code = 0, index = 0;
  for (const count of counts) {
    lengths.push({ first: code, end: code + count, index });
    code = (code + count) * 2;
    index += count;
  }
  return { lengths, values };
}

function readCode(bits, { lengths, values }) {
  let code = 0;
  for (const { first, end, index } of lengths) {
    code = code * 2 + readBit(bits);
    if (code < end) { return values[index + code - first]; }
  }
  throw new Error("the JPEG is damaged");
}

function readBit(bits) {
  if (!bits.left) {
    if (bits.at >= bits.file.length) { throw new Error("the JPEG is incomplete"); }
    bits.value = bits.file[bits.at++];
    if (bits.value === 0xFF) { bits.at++; }    // Always followed by a 0, to tell it from a marker
    bits.left = 8;
  }
  return bits.value >> --bits.left & 1;
}

// Numbers that start with a 0 bit are negative
function readSigned(bits, size) {
  let value = 0;
  for (let i = 0; i < size; i++) { value = value * 2 + readBit(bits); }
  return size && value < 2 ** (size - 1) ? value - 2 ** size + 1 : value;
}
