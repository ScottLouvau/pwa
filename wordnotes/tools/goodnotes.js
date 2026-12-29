// Reads pen strokes and pictures from a .goodnotes file. The format isn't documented, so this may stop working when GoodNotes changes it.
// It's a ZIP. Each page in notes/ is a list of protobuf messages, each after its length. An item is two messages:
//   its details:   1 = id, 3 = 1 if it was deleted, 4 = file (for pictures), 9 = a number that goes up with each change
//   its contents:  7 = { 1 = id, 2 = compressed stroke, 6 = how far it was moved after it was drawn }, or for a picture 1 = { 1 = id, 2 = { 1 = corner, 2 = size } }
// A stroke is "tpl", a list of types, then values. There are two kinds:
//   pressure pen:  the third value is its start (x, y, width) and the fourth its curves (control point, end point, with widths)
//   plain pen:     the fourth value is its start (x, y) and the fifth its curves (control point, end point)
import { inflateRawSync } from "node:zlib";
import { strokeToPath, PAGE_WIDTH } from "../ink.js";

const GOODNOTES_WIDTH = 693;    // For the same template
const SCALE = PAGE_WIDTH / GOODNOTES_WIDTH;
const CURVE_STEPS = 6;

const KINDS = {
  "vA(v)A(u)A(u)A(v)A(v)A(u)A(u)A(u)A(u)A(v)": { start: 2, curves: 3, numbers: 6, end: 3 },
  "vuA(v)A(S(uu))A(S(uuuu))vA(f)": { start: 3, curves: 4, numbers: 4, end: 2 },
};

// Returns { pageCount, readPage(index) }, where a page is { items, unknown }: items in the order drawn, which are
// { d } or { picture, x, y, width, height }, and how many strokes couldn't be read.
export function openGoodNotes(file) {
  const zip = unzip(file);
  const pages = messages(zip.read("index.notes.pb")).map((page) => text(fields(page).get(2))).filter(zip.has);
  const pictures = new Map(messages(zip.read("index.attachments.pb")).map((message) => {
    const attachment = fields(message);
    return [text(attachment.get(1)), text(attachment.get(2))];
  }));
  return {
    pageCount: pages.length,
    readPage: (index) => readItems(zip.read(pages[index]), (id) => zip.read(pictures.get(id) ?? `attachments/${id}`)),
  };
}

function readItems(page, readPicture) {
  const details = new Map(), contents = new Map();
  for (const message of messages(page)) {
    const item = fields(message);
    if (item.has(9)) {
      details.set(text(item.get(1)), { isDeleted: item.get(3)?.[0] === 1, order: item.get(9)[0], picture: item.has(4) && text(item.get(4)) });
    } else {
      const [content] = (item.get(7) ?? item.get(1) ?? []).filter((value) => typeof value !== "number").map(fields);
      if (content?.has(1)) { contents.set(text(content.get(1)), content); }
    }
  }

  const items = [];
  let unknown = 0;
  const live = [...details].filter(([id, { isDeleted }]) => !isDeleted && contents.has(id)).sort(([, a], [, b]) => a.order - b.order);
  for (const [id, { picture }] of live) {
    const content = contents.get(id);
    if (picture) {
      const [corner, size] = [1, 2].map((field) => fields(fields(content.get(2)[0]).get(field)[0]));
      const number = (point, field) => (point.get(field)?.[0].readFloatLE(0) ?? 0) * SCALE;
      items.push({ picture: readPicture(picture), x: number(corner, 1), y: number(corner, 2), width: number(size, 1), height: number(size, 2) });
      continue;
    }
    const points = content.has(2) ? strokePoints(decompress(content.get(2)[0])) : null;
    if (!points) { unknown++; continue; }
    const move = fields(content.get(6)?.[0] ?? Buffer.alloc(0));
    const [dx, dy] = [1, 2].map((field) => (move.get(field)?.[0].readFloatLE(0) ?? 0) * SCALE);
    if (points.length) { items.push({ d: strokeToPath(points.map(([x, y]) => [x + dx, y + dy])) }); }
  }
  return { items, unknown };
}

// Returns null for a kind of stroke that isn't known
function strokePoints(data) {
  const typesEnd = data.indexOf(0, 8);
  const types = data.toString("latin1", 8, typesEnd);
  const kind = KINDS[types];
  if (!kind) { return null; }

  const values = [];
  let at = typesEnd + 1;
  for (const type of types.match(/A\(S\(.*?\)\)|A\(.\)|./g)) {
    const letters = type.replace(/^A\((S\()?|\)+$/g, "");
    const size = [...letters].reduce((sum, letter) => sum + { v: 2, u: 4, f: 8 }[letter], 0);
    const count = type[0] === "A" ? data.readUInt32LE(at) : 1;
    if (type[0] === "A") { at += 4; }
    values.push({ at, size: size * count });
    at += size * count;
  }

  const read = ({ at: from, size }) => Array.from({ length: size / 4 }, (_, i) => data.readFloatLE(from + 4 * i));
  let from = read(values[kind.start]).slice(0, 2);
  if (!from.length) { return []; }
  const points = [from];
  const curves = read(values[kind.curves]);
  for (let i = 0; i + kind.numbers <= curves.length; i += kind.numbers) {
    const control = curves.slice(i, i + 2), to = curves.slice(i + kind.end, i + kind.end + 2);
    for (let step = 1; step <= CURVE_STEPS; step++) {
      const t = step / CURVE_STEPS, s = 1 - t;
      points.push([0, 1].map((k) => s * s * from[k] + 2 * s * t * control[k] + t * t * to[k]));
    }
    from = to;
  }
  return points.map(([x, y]) => [x * SCALE, y * SCALE]);
}

const text = (values) => values?.[0].toString() ?? "";

// ---- Formats ----

// Unpacks each file only when it's read, since a notebook can be very large
function unzip(file) {
  const files = new Map();
  let end = file.length - 22;
  while (file.readUInt32LE(end) !== 0x06054b50) { end--; }
  let at = file.readUInt32LE(end + 16);
  for (let i = file.readUInt16LE(end + 10); i > 0; i--) {
    const nameLength = file.readUInt16LE(at + 28);
    const name = file.toString("utf8", at + 46, at + 46 + nameLength);
    files.set(name, { method: file.readUInt16LE(at + 10), size: file.readUInt32LE(at + 20), start: file.readUInt32LE(at + 42) });
    at += 46 + nameLength + file.readUInt16LE(at + 30) + file.readUInt16LE(at + 32);
  }
  const read = (name) => {
    if (!files.has(name)) { throw new Error(`${name} is missing from the GoodNotes file`); }
    const { method, size, start } = files.get(name);
    const from = start + 30 + file.readUInt16LE(start + 26) + file.readUInt16LE(start + 28);
    const data = file.subarray(from, from + size);
    return method === 8 ? inflateRawSync(data) : data;
  };
  return { read, has: (name) => files.has(name) };
}

function readNumber(data, at) {
  let value = 0, scale = 1;
  while (true) {
    if (at >= data.length) { throw new Error("The GoodNotes data ends too soon"); }
    const byte = data[at++];
    value += (byte & 0x7f) * scale;
    if (byte < 0x80) { return [value, at]; }
    scale *= 128;
  }
}

function messages(data) {
  const found = [];
  for (let at = 0; at < data.length;) {
    const [length, start] = readNumber(data, at);
    found.push(data.subarray(start, start + length));
    at = start + length;
  }
  return found;
}

// Map of field number -> values, which are numbers or bytes
function fields(message) {
  const found = new Map();
  for (let at = 0; at < message.length;) {
    let key, value;
    [key, at] = readNumber(message, at);
    const type = key % 8, field = Math.floor(key / 8);
    if (type === 0) {
      [value, at] = readNumber(message, at);
    } else {
      let length = type === 1 ? 8 : 4;
      if (type === 2) { [length, at] = readNumber(message, at); }
      value = message.subarray(at, at + length);
      at += length;
    }
    if (!found.has(field)) { found.set(field, []); }
    found.get(field).push(value);
  }
  return found;
}

// Apple's LZ4 format: blocks that start with 'bv41' (compressed) or 'bv4-' (not), and then 'bv4$'
function decompress(data) {
  const parts = [];
  let at = 0;
  while (true) {
    const kind = data.toString("latin1", at, at + 4);
    if (kind === "bv4$") { return Buffer.concat(parts); }
    const size = data.readUInt32LE(at + 4);
    if (kind === "bv41") {
      const packed = data.readUInt32LE(at + 8);
      parts.push(unpackLz4(data.subarray(at + 12, at + 12 + packed), size));
      at += 12 + packed;
    } else if (kind === "bv4-") {
      parts.push(data.subarray(at + 8, at + 8 + size));
      at += 8 + size;
    } else {
      throw new Error("Unknown compression in this GoodNotes file");
    }
  }
}

function unpackLz4(data, size) {
  const out = Buffer.alloc(size);
  let at = 0, to = 0;
  const readLength = (length) => {
    if (length < 15) { return length; }
    let byte;
    do { byte = data[at++]; length += byte; } while (byte === 255);
    return length;
  };
  while (at < data.length) {
    const token = data[at++];
    const literals = readLength(token >> 4);
    data.copy(out, to, at, at + literals);
    at += literals;
    to += literals;
    if (at >= data.length) { break; }
    const back = data.readUInt16LE(at);
    at += 2;
    // One at a time, because a copy can overlap itself
    for (let left = readLength(token & 15) + 4; left > 0; left--) { out[to] = out[to - back]; to++; }
  }
  return out;
}
