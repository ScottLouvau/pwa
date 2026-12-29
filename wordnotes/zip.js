// Builds a ZIP without compression. That keeps it synchronous, which sharing directly from a tap requires.

const CRC_TABLE = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let bit = 0; bit < 8; bit++) { n = n & 1 ? 0xEDB88320 ^ (n >>> 1) : n >>> 1; }
  return n;
});

export function crc32(bytes) {
  let crc = 0xFFFFFFFF;
  for (const byte of bytes) { crc = CRC_TABLE[(crc ^ byte) & 0xFF] ^ (crc >>> 8); }
  return (crc ^ 0xFFFFFFFF) >>> 0;
}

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
