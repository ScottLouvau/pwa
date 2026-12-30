// Reads pictures of Wordle boards from before the Wordle app had Copy Image, and finds which games they are.
// They're screenshots cropped by hand, with different sizes, fonts and brightness, so only their tile colors are read.
// The letters come from a transcript, from the game that would have the same colors.
import { TILES, MAX_ROWS } from "../board.js";

const MAX_DARK = 42;            // The brightest that the lines between tiles get. The darkest tiles are 57.
const LINE_PART = 0.9;          // How much of a column or row must be dark to be a line
const MIN_TILE = 40;
const MAX_CROPPED = 0.15;       // How much of a tile can be missing, at the edges of the picture
const TOLERANCE = 0.05;         // How far off a tile can be, as part of its size
const MAX_GRAY = 0.15;          // How colorful a tile is, from 0 to 1. Gray ones are up to 0.08, and the others are at least 0.37.
const MIN_COLORED = 0.3;
const [GRAY, YELLOW, GREEN] = TILES;

// Returns { left, top, step, rows }, or null if it isn't a board. Rows are lists of tiles, and the rest is where they are in pixels.
export function readTiles({ pixels, width, height }) {
  const isDark = (x, y) => {
    const at = (y * width + x) * 4;
    return Math.max(pixels[at], pixels[at + 1], pixels[at + 2]) <= MAX_DARK;
  };
  const columns = findTiles(width, height, isDark), rows = findTiles(height, width, (y, x) => isDark(x, y));
  if (columns.length !== 5 || !rows.length || rows.length > MAX_ROWS) { return null; }

  // Measured from the lines, because the outside edges can be cropped
  const step = (columns[4].start - columns[1].start) / 3;
  const left = columns[1].start - step, top = rows.length > 1 ? rows[1].start - step : rows[0].end - (columns[1].end - columns[1].start);
  const isEven = (tiles, first) => tiles.every(({ start, end }, i) => {
    const middle = first + i * step + (columns[1].end - columns[1].start) / 2;
    return Math.abs((start + end) / 2 - middle) < step * (TOLERANCE + MAX_CROPPED / 2);
  });
  if (!isEven(columns, left) || !isEven(rows, top)) { return null; }

  const tiles = rows.map((_, row) => columns.map((_, column) => tileAt(pixels, width, left + column * step, top + row * step, step)));
  return tiles.flat().every(Boolean) ? { left, top, step, rows: tiles } : null;
}

// Finds the parts of a picture between dark lines, in one direction
function findTiles(length, breadth, isDark) {
  const parts = [];
  let start = -1;
  for (let i = 0; i <= length; i++) {
    let dark = 0;
    for (let j = 0; i < length && j < breadth; j++) { dark += isDark(i, j); }
    const isLine = i === length || dark > breadth * LINE_PART;
    if (!isLine && start < 0) { start = i; }
    if (isLine && start >= 0) { parts.push({ start, end: i }); start = -1; }
  }
  // Anything small is the edge of something else on the screen
  const size = Math.max(...parts.map(({ start, end }) => end - start));
  return size < MIN_TILE ? [] : parts.filter(({ start, end }) => end - start >= size * (1 - MAX_CROPPED));
}

// Looks at a strip above the letter
function tileAt(pixels, width, left, top, step) {
  let red = 0, green = 0, blue = 0;
  for (let y = Math.ceil(top + step * 0.1); y < top + step * 0.16; y++) {
    for (let x = Math.ceil(left + step * 0.1); x < left + step * 0.8; x++) {
      const at = (y * width + x) * 4;
      red += pixels[at]; green += pixels[at + 1]; blue += pixels[at + 2];
    }
  }
  const most = Math.max(red, green, blue), color = (most - Math.min(red, green, blue)) / most;
  if (color < MAX_GRAY) { return GRAY; }
  return color > MIN_COLORED && blue < green ? red > green ? YELLOW : GREEN : null;
}

// boards: lists of rows from readTiles, in the order they are in the notebook. games: [{ guesses, answer }], roughly in the same order.
// Returns the game for each board, or undefined if there's none with the same colors or it isn't clear which.
export function matchGames(boards, games) {
  const colors = games.map(({ guesses, answer }) => guesses.map((guess) => tilesFor(guess, answer)));
  const isSame = (board, game) => board.length === colors[game].length
    && board.every((tiles, row) => tiles.every((tile, column) => tile === colors[game][row][column]));
  const options = boards.map((board) => games.flatMap((_, game) => isSame(board, game) ? [game] : []));

  // Find the most boards whose games are in order. best[i][j] is how many, from board i and game j on.
  const best = Array.from({ length: boards.length + 1 }, () => new Uint16Array(games.length + 1));
  for (let i = boards.length - 1; i >= 0; i--) {
    const matches = new Set(options[i]);
    for (let j = games.length - 1; j >= 0; j--) {
      best[i][j] = Math.max(best[i + 1][j], best[i][j + 1], matches.has(j) ? 1 + best[i + 1][j + 1] : 0);
    }
  }
  const found = new Array(boards.length);
  for (let i = 0, j = 0; i < boards.length && j < games.length;) {
    if (options[i].includes(j) && best[i][j] === 1 + best[i + 1][j + 1]) { found[i++] = j++; }
    else if (best[i][j] === best[i + 1][j]) { i++; }
    else { j++; }
  }

  // Any others are out of order, such as games that were dated the wrong year
  const used = new Set(found);
  options.forEach((all, i) => {
    const unused = all.filter((game) => !used.has(game));
    if (found[i] === undefined && unused.length === 1) { found[i] = unused[0]; used.add(unused[0]); }
  });
  return found.map((game) => games[game]);
}

export function tilesFor(guess, answer) {
  const tiles = [...guess].map((letter, i) => letter === answer[i] ? GREEN : GRAY);
  const left = [...answer].filter((letter, i) => letter !== guess[i]);
  return tiles.map((tile, i) => {
    const at = tile === GRAY ? left.indexOf(guess[i]) : -1;
    if (at < 0) { return tile; }
    left.splice(at, 1);
    return YELLOW;
  });
}
