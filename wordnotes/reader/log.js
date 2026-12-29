// Turns a page of writing and boards into a plain text log of its games.
import { newStroke, shapeOf, matchGlyph, joinBoxes } from "./glyphs.js";
import { findWords } from "./words.js";
import { SAMPLES } from "./samples.js";
import { WORDS } from "./word-list.js";

const GAME_2_TOP = 612;                 // The second game is in the lower half of the page
const DATE_LEFT = 490;                  // The date is above the first board
const DATE_RIGHT = 640;                 // Leaves out any note after it
const DATE_BOTTOM = 36;
const FIRST_YEAR = 2022;                // Only look for dates in these years
const LAST_YEAR = 2035;
const MAX_DATE_COST = 0.2;              // Average distance per line
const SURE_DATE_MARGIN = 0.05;
const MAX_DATE_CHOICES = 40;
const MAX_GAP = 21;                      // Days between pages. Any more, and they don't say much about a page between them.
const GREEN = /<path[^>]*fill="hsl\(115, 29%, 43%\)"[^>]*>/;

const samples = SAMPLES.map(([label, , ...paths]) => ({ label, ...shapeOf(paths.map(newStroke)) }));
const wordList = WORDS.match(/.{5}/g);

// lines:  SVG paths in the order drawn
// boards: [{ y, svg, after }], where svg is the board's own SVG text (null for a PNG) and after is how many lines came before it
// Returns [{ date, isDateSure, dateChoices, number, guesses, answer, hasBoard, words }] for halves with a board or words
export function readGames(lines, boards) {
  const strokes = lines.map(newStroke);
  const date = findDate(strokes);
  const words = findWords(strokes, samples, wordList);
  const games = [];
  for (const number of [1, 2]) {
    const isHere = (y) => (y >= GAME_2_TOP - 18) === (number === 2);
    const board = boards.find(({ y }) => isHere(y));
    const found = words.filter(({ row }) => isHere(row * 36));
    if (!board && !found.length) { continue; }

    // Words after the board were written once the game was over. If everything is after it, the order wasn't recorded.
    const hasOrder = board && found.some(({ firstLine }) => firstLine < board.after);
    games.push({
      ...date, number, hasBoard: Boolean(board), ...readBoard(board?.svg),
      words: found.map((word) => ({ ...word, isLater: Boolean(hasOrder) && word.firstLine >= board.after })),
    });
  }
  return games;
}

// Pages are in date order, so use the pages around a hard-to-read date to settle it.
// pages: what readGames returned for each page, in order. Changes their dates.
export function settleDates(pages) {
  const day = (date) => Date.parse(date) / 864e5;
  const sure = pages.map(([game]) => game?.isDateSure ? day(game.date) : null);
  for (const [i, games] of pages.entries()) {
    if (!games.length || games[0].isDateSure) { continue; }
    const before = sure.slice(0, i).findLast((date) => date !== null), after = sure.slice(i + 1).find((date) => date !== null);
    const first = before ?? after - MAX_GAP, last = after ?? before + MAX_GAP;
    if (!(last - first <= MAX_GAP && last >= first)) { continue; }
    const [best, next] = games[0].dateChoices.filter(({ date }) => day(date) >= first && day(date) <= last);
    if (!best) { continue; }
    for (const game of games) { game.date = best.date; game.isDateSure = !next || next.cost - best.cost >= SURE_DATE_MARGIN; }
  }
}

export function formatGames(games, pageNumber) {
  return games.map(({ date, isDateSure, number, guesses, answer, hasBoard, words }) => {
    const day = date ? `${date}${isDateSure ? "" : " (check date)"}` : `Page ${pageNumber}`;
    const list = (label, chosen) => chosen.length ? [`${label}: ${chosen.map(formatWord).join(", ")}`] : [];
    const text = [
      ...list("Found", words.filter((word) => !word.isLater)),
      ...list("After the game", words.filter((word) => word.isLater)),
    ];
    if (hasBoard && !guesses.length) { text.unshift("(The board is a picture, so its guesses can't be read.)"); }
    return [
      `=== ${day}, Game ${number}${answer ? `, ${answer}` : ""} ===`,
      ...guesses,
      ...(guesses.length && text.length ? [""] : []),
      ...text,
    ].join("\n");
  }).join("\n\n");
}

// Notes go in brackets: x and ? are marks from the page, and "or" is a close second choice
function formatWord({ word, isSure, next, mark, marked, alternates }) {
  const notes = [mark, marked && `mark on ${[...marked].join(", ")}`, isSure ? "" : `or ${next}?`].filter(Boolean);
  const others = alternates.filter((other) => !other.isMarked).map((other) => other.word);
  return [`${word}${notes.length ? ` [${notes.join(", ")}]` : ""}`, ...others].join(", ");
}

// Boards copied from the Wordle app as SVG have their guesses as text
function readBoard(svg) {
  const guesses = [...(svg ?? "").matchAll(/<text\b[^>]*>([A-Z]{5})<\/text>/g)].map(([, guess]) => guess);
  if (!guesses.length) { return { guesses, answer: "" }; }

  // The answer is the last guess, if its tiles are all green
  const tiles = [...svg.matchAll(/M\d+ (\d+)h/g)].map(([, top]) => Number(top)).filter((top) => top > 0);
  const green = (GREEN.exec(svg)?.[0] ?? "").matchAll(/M\d+ (\d+)h/g);
  const isSolved = [...green].filter(([, top]) => Number(top) === Math.max(...tiles)).length === 5;
  return { guesses, answer: isSolved ? guesses[guesses.length - 1] : "?" };
}

// Compare the writing to every possible date, which is much more reliable than reading each digit alone
function findDate(strokes) {
  // From left to right, in case part of it was rewritten later, and without any underlines
  const lines = strokes
    .filter(({ box }) => box.x > DATE_LEFT && box.x < DATE_RIGHT && box.y < DATE_BOTTOM && !(box.height < 2.5 && box.width > 5 && box.y > DATE_BOTTOM / 2 + 4))
    .sort((a, b) => a.box.x - b.box.x);
  if (lines.length < 8 || lines.length > 20) { return { date: null, isDateSure: false, dateChoices: [] }; }

  const matches = new Map();
  const costOf = (start, count, character) => {
    const key = start * 4 + count;
    if (!matches.has(key)) {
      const chosen = lines.slice(start, start + count);
      const box = joinBoxes(chosen.map((line) => line.box));
      matches.set(key, box.width > 16 ? {} : matchGlyph(chosen, dateSamples));
    }
    return Math.min(0.5, matches.get(key)[character] ?? 0.5);
  };

  const choices = [];
  for (const date of possibleDates()) {
    // costs[i]: the best way to draw the date so far with the first i lines
    let costs = new Array(lines.length + 1).fill(Infinity);
    costs[0] = 0;
    for (const character of date) {
      const next = new Array(lines.length + 1).fill(Infinity);
      for (let i = 0; i < lines.length; i++) {
        if (costs[i] === Infinity) { continue; }
        for (let count = 1; count <= 2 && i + count <= lines.length; count++) {
          next[i + count] = Math.min(next[i + count], costs[i] + count * costOf(i, count, character));
        }
      }
      costs = next;
    }
    choices.push({ date, cost: costs[lines.length] });
  }
  choices.sort((a, b) => a.cost - b.cost);
  const [first, second] = choices, isReadable = first.cost / lines.length <= MAX_DATE_COST;
  return {
    date: isReadable ? first.date : null,
    isDateSure: isReadable && second.cost - first.cost >= SURE_DATE_MARGIN,
    dateChoices: choices.slice(0, MAX_DATE_CHOICES).filter(({ cost }) => cost < Infinity),
  };
}

const dateSamples = samples.filter(({ label }) => /^[\d/]$/.test(label));

function* possibleDates() {
  for (let year = FIRST_YEAR; year <= LAST_YEAR; year++) {
    for (let month = 1; month <= 12; month++) {
      const days = new Date(year, month, 0).getDate();
      for (let day = 1; day <= days; day++) { yield `${month}/${day}/${year}`; }
    }
  }
}
