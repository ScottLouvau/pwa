// Makes the pages from convert.js the same as from Export Page: each has its own images inside it, as SVG for Wordle boards or as small PNGs.
//   node tools/export.js notebook-folder output-folder [transcript.txt]
// The transcript is for boards from before the Wordle app had Copy Image. They're replaced if it has a game with the same tile colors.
// Zip the output folder to import it as a workbook.
import { readFileSync, readdirSync, writeFileSync, mkdirSync } from "node:fs";
import { basename, join } from "node:path";
import { STEP, EDGE, WIDTH, readBoard, boardToSvg } from "../board.js";
import { MAX_WIDTH, palettePng } from "../png.js";
import { jpegPixels } from "./jpeg-pixels.js";
import { pngPixels } from "./png-pixels.js";
import { loadTranscript } from "./pages.js";
import { readTiles, matchGames } from "./screenshots.js";

// What measureText gives in the Wordle app on iPad for bold 66px Arial, from where its letters are in boards copied as PNGs
const LETTER_WIDTHS = {
  A: 48, B: 48, C: 48, D: 48, E: 46, F: 42, G: 52, H: 48, I: 20, J: 38, K: 48, L: 42, M: 56,
  N: 48, O: 52, P: 46, Q: 52, R: 48, S: 46, T: 42, U: 48, V: 46, W: 64, X: 46, Y: 46, Z: 42,
};
const measure = (letter) => ({ actualBoundingBoxRight: LETTER_WIDTHS[letter], actualBoundingBoxAscent: "CGOQS".includes(letter) ? 50 : 48 });

const IMAGE = /<image href="([^"]*)" x="([^"]*)" y="([^"]*)" width="([^"]*)" height="([^"]*)" data-after="(\d+)"\/>/g;

const [notebook, output, transcript] = process.argv.slice(2);
if (!output) {
  console.error("Usage: node tools/export.js notebook-folder output-folder [transcript.txt]");
  process.exit(1);
}
const pages = readdirSync(notebook).filter((name) => /^page-\d+\.svg$/.test(name)).sort()
  .map((name) => ({ name, svg: readFileSync(join(notebook, name), "utf8") }));

// Read every picture first, because older boards are found by their order
const pictures = new Map(), screenshots = [];
for (const { name, svg } of pages) {
  const images = [...svg.matchAll(IMAGE)].map(([, href, x, y]) => ({ href, x: Number(x), y: Number(y) }));
  images.sort((a, b) => a.y - b.y || a.x - b.x);
  for (const { href } of images) {
    if (pictures.has(href)) { continue; }
    const image = readPicture(href);
    const board = readBoard(image.pixels, image.width, image.height);
    const picture = board ? { board } : { image, tiles: readTiles(image) };
    pictures.set(href, picture);
    if (picture.tiles) { screenshots.push({ page: name, picture }); }
  }
}

const games = transcript ? [...loadTranscript(transcript).values()] : [];
matchGames(screenshots.map(({ picture }) => picture.tiles.rows), games).forEach((game, i) => {
  const { page, picture } = screenshots[i];
  if (!game) { console.log(`${page}: no game in the transcript has the same colors as a board, so it's still a PNG`); return; }
  picture.board = picture.tiles.rows.map((tiles, row) => ({ guess: game.guesses[row], tiles }));
});

mkdirSync(output, { recursive: true });
const count = { copied: 0, matched: 0, png: 0 };
for (const { name, svg } of pages) {
  const hrefs = new Map();
  for (const [, href] of svg.matchAll(IMAGE)) { hrefs.set(href, await toDataUrl(pictures.get(href))); }
  writeFileSync(join(output, name), svg.replace(IMAGE, (_, href, x, y, width, height, after) => {
    const { board, tiles, image } = pictures.get(href);
    count[tiles && board ? "matched" : board ? "copied" : "png"]++;
    const place = tiles && board ? placeBoard(tiles, image, board.length, Number(x), Number(y), Number(width)) : { x, y, width, height };
    return `<image href="${hrefs.get(href)}" x="${place.x}" y="${place.y}" width="${place.width}" height="${place.height}" data-after="${after}"/>`;
  }));
}
console.log(`${basename(notebook)}: ${pages.length} pages, with ${count.copied} boards from Copy Image, ${count.matched} from the transcript, and ${count.png} other pictures`);

function readPicture(href) {
  const bytes = readFileSync(join(notebook, href));
  const image = bytes[0] === 0xFF ? jpegPixels(bytes) : pngPixels(bytes);
  if (!image) { throw new Error(`${href} is a kind of picture that can't be read`); }
  return image;
}

async function toDataUrl({ board, image }) {
  if (board) { return `data:image/svg+xml;base64,${Buffer.from(boardToSvg(board, measure)).toString("base64")}`; }
  const { pixels, width, height } = shrink(image);
  const png = await palettePng(pixels, width, height);
  if (!png) { throw new Error("a picture has too many colors for a palette"); }
  return `data:image/png;base64,${Buffer.from(png).toString("base64")}`;
}

// Puts the new board's tiles where the old one's were, because it was cropped differently
function placeBoard({ left, top, step }, image, rows, x, y, width) {
  const scale = width / image.width, newScale = step * scale / STEP;
  const round = (n) => Math.round(n * 100) / 100;
  return {
    x: round(x + left * scale - EDGE * newScale), y: round(y + top * scale - EDGE * newScale),
    width: round(WIDTH * newScale), height: round((rows * STEP - 1) * newScale),
  };
}

// The same size as from shrinkImage. Each pixel is the average of the part of the picture it covers.
function shrink(image) {
  if (image.width <= MAX_WIDTH) { return image; }
  const width = MAX_WIDTH, height = Math.max(1, Math.round(image.height * MAX_WIDTH / image.width));
  const pixels = new Uint8ClampedArray(width * height * 4);
  const across = covered(image.width, width), down = covered(image.height, height);
  for (let y = 0, at = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      for (let k = 0; k < 4; k++, at++) {
        let sum = 0;
        for (const [fromY, partY] of down[y]) {
          for (const [fromX, partX] of across[x]) { sum += image.pixels[(fromY * image.width + fromX) * 4 + k] * partY * partX; }
        }
        pixels[at] = sum;
      }
    }
  }
  return { pixels, width, height };
}

// For each new pixel, the old ones it covers and how much of it each one is
function covered(oldSize, size) {
  const scale = oldSize / size;
  return Array.from({ length: size }, (_, i) => {
    const start = i * scale, end = start + scale, parts = [];
    for (let from = Math.floor(start); from < Math.min(end, oldSize); from++) {
      parts.push([from, (Math.min(end, from + 1) - Math.max(start, from)) / scale]);
    }
    return parts;
  });
}
