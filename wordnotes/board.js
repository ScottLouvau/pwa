// Recognizes PNG boards copied from the Wordle app, and makes the same SVG that the app does.
// Letters are compared by how much of each small block they cover, not exactly, because iPadOS updates change their edges a little.

const TILE = 112;
export const STEP = 121;        // From one tile to the next
export const EDGE = 4;          // Around the whole board
export const WIDTH = 5 * STEP - 1;
export const MAX_ROWS = 6;

export const GREEN = "hsl(115, 29%, 43%)";
const BACKGROUND = { fill: "hsl(240, 3%, 7%)", rgb: [17, 17, 18] };
export const TILES = [
  { fill: "hsl(240, 2%, 23%)", rgb: [57, 57, 60] },
  { fill: "hsl(49, 51%, 47%)", rgb: [181, 159, 59] },
  { fill: GREEN, rgb: [83, 141, 78] },
];
const COLOR_TOLERANCE = 6;      // For each of red, green and blue

// The part of a tile that letters are in, in blocks of 8 x 8 pixels
const BLOCK = 8;
const COLUMNS = 9, LEFT = 20;
const ROWS = 8, TOP = 24;
const MAX_DISTANCE = 0.018;     // Average difference in coverage. The most alike letters, O and Q, are 0.036 apart.

// How much of each block is covered, from 0 to f, by row. Averaged from the boards in the Wordle V13 T2 notebook.
const LETTERS = {
  A: "000000000 0005e3000 000bd9000 002f4e100 008c5e600 00ebacc00 05e001f30 000000000",
  B: "000000000 00ceec400 00d518b00 00da8d600 00d96ab00 00d405f00 00dffe700 000000000",
  C: "000000000 0019db300 00ba39c00 01f300000 01f200000 00d605c00 004ece600 000131000",
  D: "000000000 00cedb200 00e52ab00 00e403f00 00e403f00 00e408c00 00effc300 000000000",
  E: "000000000 00beee800 00c711100 00cb99300 00ca66200 00c600000 00cfffb00 000000000",
  F: "000000000 007eee700 008b11100 008d88100 008d77100 008a00000 008a00000 000000000",
  G: "000000000 002adb400 00d838d00 04e001100 05e06ef30 01f402f30 006eceb10 000132000",
  H: "000000000 00c405b00 00d406c00 00db9bc00 00d969c00 00d406c00 00d406c00 000000000",
  I: "000000000 0003e0000 0003f0000 0003f0000 0003f0000 0003f0000 0003f0000 000000000",
  J: "000000000 00002e100 00002f100 00002f100 00002f100 00973f000 005ee8000 000110000",
  K: "000000000 00c409b10 00d59d200 00dbf4000 00ddac000 00d51e700 00d506e20 000000000",
  L: "000000000 006900000 007b00000 007b00000 007b00000 007b00000 007fffa00 000000000",
  M: "000000000 06e708e40 06eb0de40 06be3dc40 06acaac40 06a8f6c40 06a4f2c40 000000000",
  N: "000000000 00c704b00 00df25c00 00dcb5c00 00d4dac00 00d35fc00 00d30bc00 000000000",
  O: "000000000 003bdb300 01e828d10 05e000e40 05d000e50 02f304f20 007ece600 000131000",
  P: "000000000 00bedc300 00c72aa00 00c84ba00 00cdba200 00c600000 00c600000 000000000",
  Q: "000000000 003bdb300 01e828e10 05e000e40 05d000e50 02f388f20 007edfd20 000131630",
  R: "000000000 00ceed500 00d517d00 00d96bb00 00dacc100 00d41e700 00d405e20 000000000",
  S: "000000000 003cda100 00c72c600 00ad94000 0006ae700 00c408a00 008ece400 000231000",
  T: "000000000 00deeea00 0014f1100 0003f0000 0003f0000 0003f0000 0003f0000 000000000",
  U: "000000000 00c405b00 00e406c00 00e406c00 00e406c00 00c708b00 005eee400 000010000",
  V: "000000000 03d104d00 00d609900 008b0e400 002f5d000 000ce8000 0007f3000 000000000",
  W: "000000000 5c05e30d2 2f1ae73e0 0d4e8b7a0 0aad1ea70 06f90cf30 03f508e00 000000000",
  X: "000000000 00c70a900 004e7e100 0009f6000 000bf7000 006e6e200 02e60ac00 000000000",
  Y: "000000000 02d407b00 007c2e400 000dd9000 0005f1000 0003e0000 0003e0000 000000000",
  Z: "000000000 009eee900 00116f400 0002e7000 001c90000 00ac00000 01ffffb00 000000000",
};

// pixels: 4 bytes each, as from getImageData. Returns [{ guess, tiles }], or null if it isn't exactly a board.
export function readBoard(pixels, width, height) {
  const rows = (height + 1) / STEP;
  if (width !== WIDTH || !Number.isInteger(rows) || rows < 1 || rows > MAX_ROWS) { return null; }

  const board = [];
  for (let row = 0; row < rows; row++) {
    let guess = "";
    const tiles = [];
    for (let column = 0; column < 5; column++) {
      const left = EDGE + column * STEP, top = EDGE + row * STEP;
      const tile = TILES.find(({ rgb }) => isColor(pixels, (top * width + left) * 4, rgb));
      const letter = tile && readLetter(coverage(pixels, width, left + LEFT, top + TOP, tile.rgb));
      if (!letter) { return null; }
      guess += letter;
      tiles.push(tile);
    }
    board.push({ guess, tiles });
  }
  return isPlain(pixels, width, height, board) ? board : null;
}

// Whether everything outside the letters is as expected, so that nothing else in the picture would be lost
function isPlain(pixels, width, height, board) {
  for (let y = 0, at = 0; y < height; y++) {
    const row = Math.floor((y - EDGE) / STEP), inY = y - EDGE - row * STEP;
    for (let x = 0; x < width; x++, at += 4) {
      const column = Math.floor((x - EDGE) / STEP), inX = x - EDGE - column * STEP;
      const isTile = x >= EDGE && y >= EDGE && inX < TILE && inY < TILE;
      const isLetter = isTile && inX >= LEFT && inX < LEFT + COLUMNS * BLOCK && inY >= TOP && inY < TOP + ROWS * BLOCK;
      if (!isLetter && !isColor(pixels, at, (isTile ? board[row].tiles[column] : BACKGROUND).rgb)) { return false; }
    }
  }
  return true;
}

function isColor(pixels, at, rgb) {
  return rgb.every((value, i) => Math.abs(pixels[at + i] - value) <= COLOR_TOLERANCE);
}

// How much of each block is white instead of the tile's color, from 0 to 1
function coverage(pixels, width, left, top, [, , blue]) {
  const blocks = new Array(COLUMNS * ROWS).fill(0);
  for (let y = 0; y < ROWS * BLOCK; y++) {
    for (let x = 0; x < COLUMNS * BLOCK; x++) {
      // Blue differs the most from white in every tile color
      const white = (pixels[((top + y) * width + left + x) * 4 + 2] - blue) / (255 - blue);
      blocks[Math.floor(y / BLOCK) * COLUMNS + Math.floor(x / BLOCK)] += white / BLOCK ** 2;
    }
  }
  return blocks;
}

function readLetter(blocks) {
  let nearest = MAX_DISTANCE, found = null;
  for (const [letter, digits] of Object.entries(LETTERS)) {
    const expected = digits.replaceAll(" ", "");
    const distance = blocks.reduce((sum, value, i) => sum + Math.abs(value - parseInt(expected[i], 16) / 15), 0) / blocks.length;
    if (distance < nearest) { nearest = distance; found = letter; }
  }
  return found;
}

// Returns { bytes, width, height } for a board PNG, or null for any other image
export async function convertBoard(blob) {
  const source = await createImageBitmap(blob);
  const { width, height } = source;
  try {
    if (width !== WIDTH || height > MAX_ROWS * STEP) { return null; }
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d", { willReadFrequently: true });
    context.drawImage(source, 0, 0);
    const board = readBoard(context.getImageData(0, 0, width, height).data, width, height);
    context.font = "bold 66px Arial";
    return board && { bytes: new TextEncoder().encode(boardToSvg(board, (letter) => context.measureText(letter))), width, height };
  } finally {
    source.close();
  }
}

// The same as toClipboardImage in the Wordle app, so boards look alike and can be read alike however they were pasted
// measure: returns a letter's size, like measureText
export function boardToSvg(board, measure) {
  const round = (n) => Math.round(n * 10) / 10;
  const height = board.length * STEP - 1;
  const paths = new Map();
  let text = "";
  board.forEach(({ guess, tiles }, row) => {
    const lefts = [], bottoms = [];
    tiles.forEach(({ fill }, column) => {
      const left = EDGE + column * STEP, top = EDGE + row * STEP;
      const { actualBoundingBoxRight, actualBoundingBoxAscent } = measure(guess[column]);
      lefts.push(round(left + (TILE - actualBoundingBoxRight) / 2));
      bottoms.push(round(top + (TILE + actualBoundingBoxAscent) / 2));
      paths.set(fill, `${paths.get(fill) ?? ""}M${left} ${top}h${TILE}v${TILE}h-${TILE}z`);
    });
    text += `<text x="${lefts.join(" ")}" y="${bottoms.join(" ")}">${guess}</text>`;
  });
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${WIDTH}" height="${height}">`
    + `<path fill="${BACKGROUND.fill}" d="M0 0h${WIDTH}v${height}H0z"/>`
    + [...paths].map(([fill, d]) => `<path fill="${fill}" d="${d}"/>`).join("")
    + `<g fill="white" font-family="Arial" font-weight="bold" font-size="66">${text}</g></svg>`;
}
