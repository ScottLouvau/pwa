// Writes and reads ZIP files.

const CRC_TABLE = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let bit = 0; bit < 8; bit++) { n = n & 1 ? 0xEDB88320 ^ (n >>> 1) : n >>> 1; }
  return n;
});

export function crc32(bytes) {
  let crc = 0xFFFFFFFF;
  for (const byte of bytes) { crc = CRC_TABLE[(crc ^ byte) & 0xFF] ^ (crc >>> 8); }
  return (crc ^ 0xFFFFFFFF) >>> 0;
}

// Doesn't compress. That keeps it synchronous, which sharing directly from a tap requires.
// files: [{ name, bytes }]. Returns the pieces to make a Blob or File from.
export function zip(files, now = new Date()) {
  const time = now.getHours() << 11 | now.getMinutes() << 5 | now.getSeconds() >> 1;
  const date = (now.getFullYear() - 1980) << 9 | (now.getMonth() + 1) << 5 | now.getDate();
  const parts = [], directory = [];
  let offset = 0;

  for (const { name, bytes } of files) {
    const nameBytes = new TextEncoder().encode(name);
    const shared = [
      [2, 20], [2, 0], [2, 0], [2, time], [2, date], [4, crc32(bytes)],
      [4, bytes.length], [4, bytes.length], [2, nameBytes.length], [2, 0],
    ];
    const header = record([4, 0x04034B50], ...shared);
    parts.push(header, nameBytes, bytes);
    directory.push(record([4, 0x02014B50], [2, 20], ...shared, [2, 0], [2, 0], [2, 0], [4, 0], [4, offset]), nameBytes);
    offset += header.length + nameBytes.length + bytes.length;
  }

  const directorySize = directory.reduce((sum, part) => sum + part.length, 0);
  const end = record([4, 0x06054B50], [2, 0], [2, 0], [2, files.length], [2, files.length], [4, directorySize], [4, offset], [2, 0]);
  return [...parts, ...directory, end];
}

// Returns a Map of name -> bytes. Also reads compressed files, in case the export was unpacked and zipped again.
export async function unzip(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  let end = bytes.length - 22;
  while (end >= 0 && view.getUint32(end, true) !== 0x06054B50) { end--; }
  if (end < 0) { throw new Error("it isn't a complete ZIP file"); }

  const files = new Map();
  let at = view.getUint32(end + 16, true);
  for (let left = view.getUint16(end + 10, true); left > 0; left--) {
    const method = view.getUint16(at + 10, true);
    const crc = view.getUint32(at + 16, true);
    const size = view.getUint32(at + 20, true);
    const nameLength = view.getUint16(at + 28, true);
    const header = view.getUint32(at + 42, true);
    const name = new TextDecoder().decode(bytes.subarray(at + 46, at + 46 + nameLength));
    at += 46 + nameLength + view.getUint16(at + 30, true) + view.getUint16(at + 32, true);
    if (name.endsWith("/")) { continue; }

    const start = header + 30 + view.getUint16(header + 26, true) + view.getUint16(header + 28, true);
    let data = bytes.slice(start, start + size);
    if (method === 8) {
      const stream = new Blob([data]).stream().pipeThrough(new DecompressionStream("deflate-raw"));
      data = new Uint8Array(await new Response(stream).arrayBuffer());
    }
    if (![0, 8].includes(method) || crc32(data) !== crc) { throw new Error(`${name} in it is damaged`); }
    files.set(name, data);
  }
  return files;
}

// Little-endian fields: [size in bytes, value]
function record(...fields) {
  const bytes = new Uint8Array(fields.reduce((sum, [size]) => sum + size, 0));
  const view = new DataView(bytes.buffer);
  let at = 0;
  for (const [size, value] of fields) {
    if (size === 2) { view.setUint16(at, value, true); } else { view.setUint32(at, value, true); }
    at += size;
  }
  return bytes;
}
