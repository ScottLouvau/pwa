// Reads the guesses from a picture of a Wordle board.
import { readBoard, GREEN } from "../board.js";
import { pngPixels } from "./png-pixels.js";

const NOT_READ = { guesses: [], answer: "" };

// bytes: a PNG or SVG. Returns { guesses, answer }. The answer is "?" if it wasn't guessed.
// There are no guesses if it's another kind of picture, or a board that didn't come from the Wordle app's Copy Image.
export function readBoardImage(bytes) {
  if (bytes?.[0] === 0x89) { return readPng(bytes); }
  return bytes?.[0] === 0x3C ? readSvg(new TextDecoder().decode(bytes)) : NOT_READ;    // "<"
}

function readPng(bytes) {
  const image = pngPixels(bytes);
  const board = image && readBoard(image.pixels, image.width, image.height);
  if (!board) { return NOT_READ; }
  const { guess, tiles } = board[board.length - 1];
  return { guesses: board.map((row) => row.guess), answer: tiles.every(({ fill }) => fill === GREEN) ? guess : "?" };
}

// Guesses are text in an SVG
function readSvg(svg) {
  const guesses = [...svg.matchAll(/<text\b[^>]*>([A-Z]{5})<\/text>/g)].map(([, guess]) => guess);
  if (!guesses.length) { return NOT_READ; }

  // The answer is the last guess, if its tiles are all green
  const tiles = [...svg.matchAll(/M\d+ (\d+)h/g)].map(([, top]) => Number(top)).filter((top) => top > 0);
  const green = (svg.match(/<path[^>]*>/g).find((path) => path.includes(GREEN)) ?? "").matchAll(/M\d+ (\d+)h/g);
  const isSolved = [...green].filter(([, top]) => Number(top) === Math.max(...tiles)).length === 5;
  return { guesses, answer: isSolved ? guesses[guesses.length - 1] : "?" };
}
