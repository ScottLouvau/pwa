// Finds candidate words on a page: one letter in each of five neighboring cells.
// That skips position maps, which leave cells empty, and '!' lines and notes, which are written closer together.
import { matchGlyph, closest, joinBoxes } from "./glyphs.js";

const CELL = 36;
const COLUMNS = [72, 288];      // Left edges of the two five-cell blocks used for words
const ROWS = 33;
const LETTER_Y = 20;            // Letters sit a little below the middle of a cell
const MAX_LETTER = 20;
const MAX_LINES = 4;            // The most lines in one character

const MAX_COST = 0.17;          // Average distance per letter. Past this, it isn't a word.
const MAX_OVERRULE = 0.12;      // The most the word list may overrule the best match for any one letter
const SURE_MARGIN = 0.06;       // Another word this close means it needs checking
const UNKNOWN = 0.35;           // Distance to use for a letter with no match

// strokes: from newStroke, in the order drawn. samples: [{ label, count, points }]. wordList: uppercase words.
// Returns [{ word, isSure, next, mark, alternates: [{ position, letter, word, mark }], row, column }]
export function findWords(strokes, samples, wordList) {
  const characters = splitCharacters(strokes, samples);
  const known = new Set(wordList);
  const words = [];
  for (const left of COLUMNS) {
    for (let row = 0; row < ROWS; row++) {
      const cells = findCells(strokes, characters, samples, left, row * CELL);
      const word = cells && chooseWord(cells, wordList);
      if (word) { words.push({ ...word, cells, left, row, column: left === COLUMNS[0] ? "left" : "middle", alternates: [] }); }
    }
  }
  addAlternates(words, strokes, samples, known);

  return words.map(({ word, next, isSure, cells, left, row, column, alternates }) => {
    const mark = findMark(characters, left + 5 * CELL, row * CELL);
    return { word, isSure, next, mark, alternates, row, column };
  });
}

// Split lines into characters by finding the split with the best matches overall
export function splitCharacters(strokes, samples) {
  const best = [{ cost: 0 }];
  for (let start = 0; start < strokes.length; start++) {
    for (let count = 1; count <= MAX_LINES && start + count <= strokes.length; count++) {
      const lines = strokes.slice(start, start + count);
      const box = joinBoxes(lines.map((line) => line.box));
      if (count > 1 && (box.width > MAX_LETTER || box.height > 26)) { break; }

      const gap = widestGap(lines);
      if (gap > Math.max(3, box.height * 0.4)) { continue; }
      const match = matchGlyph(lines, samples);
      const next = strokes[start + count];
      const cost = best[start].cost + 0.06 + 0.03 * gap
        + count * Math.min(0.4, closest(match).distance)
        + (next && isCrossing(box, next.box) ? 0.2 : 0);
      if (!(best[start + count]?.cost <= cost)) { best[start + count] = { cost, start, lines, match, box }; }
    }
  }

  const characters = [];
  for (let end = strokes.length; end > 0; end = best[end].start) { characters.unshift(best[end]); }
  return characters;
}

// The farthest any line starts from the ones before it
function widestGap(lines) {
  let gap = 0;
  for (let i = 1; i < lines.length; i++) {
    const before = joinBoxes(lines.slice(0, i).map((line) => line.box)), { box } = lines[i];
    gap = Math.max(gap, box.left - before.right, before.left - box.right, box.top - before.bottom);
  }
  return gap;
}

// Lines that overlap this much are probably the same character
function isCrossing(a, b) {
  const across = Math.min(a.right, b.right) - Math.max(a.left, b.left);
  const down = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
  return across > 0.4 * Math.min(a.width, b.width) && down > 0 && Math.max(b.width, b.height) > 2;
}

// Returns five { match, box, lines }, or null if a cell is empty or the row is packed with other writing
function findCells(strokes, characters, samples, left, top) {
  const nearby = strokes.filter(({ box }) => box.y >= top - 2 && box.y < top + 40 && box.x > left - 4 && box.x < left + 5 * CELL + 4);
  const cells = [];
  for (let i = 0; i < 5; i++) {
    const x = left + CELL * i + CELL / 2, y = top + LETTER_Y;
    const inside = nearby.filter(({ box }) => Math.abs(box.x - x) < 12 && Math.abs(box.y - y) < 11);
    const fromMiddle = ({ box }) => Math.hypot(box.x - x, box.y - y);
    const [character] = characters
      .filter(({ lines, box }) => lines.some((line) => inside.includes(line))
        && box.width < MAX_LETTER && box.height < MAX_LETTER && Math.max(box.width, box.height) >= 6)
      .sort((a, b) => fromMiddle(a) - fromMiddle(b));
    if (!character) { return null; }

    // Also try everything in the middle of the cell as one letter, in case it was split wrongly
    let { lines, box } = character;
    const match = capitals(character.match);
    const whole = joinBoxes(inside.map((line) => line.box));
    if (inside.length <= MAX_LINES + 1 && whole.width < MAX_LETTER && whole.height < MAX_LETTER) {
      const wholeMatch = capitals(matchGlyph(inside, samples));
      if (closest(wholeMatch).distance <= closest(match).distance) { lines = inside; box = whole; }
      for (const letter in wholeMatch) { match[letter] = Math.min(match[letter] ?? 1, wholeMatch[letter]); }
    }
    if (box.height < 5.5) { return null; }
    cells.push({ match, box, lines });
  }

  const letters = new Set(cells.flatMap((cell) => cell.lines));
  const middle = cells.reduce((sum, cell) => sum + cell.box.y, 0) / 5;
  const others = nearby.filter((line) => !letters.has(line)
    && Math.abs(line.box.y - middle) < 4.5 && Math.max(line.box.width, line.box.height) > 5);
  return others.length > 2 ? null : cells;
}

function chooseWord(cells, wordList) {
  let first = { word: "", cost: Infinity }, second = first;
  for (const word of wordList) {
    let cost = 0;
    for (let i = 0; i < 5 && cost < second.cost; i++) { cost += Math.min(UNKNOWN, cells[i].match[word[i]] ?? UNKNOWN); }
    if (cost < first.cost) { second = first; first = { word, cost }; } else if (cost < second.cost) { second = { word, cost }; }
  }
  const overruled = Math.max(...cells.map(({ match }, i) => (match[first.word[i]] ?? 0.5) - closest(match).distance));
  if (first.cost / 5 >= MAX_COST || overruled >= MAX_OVERRULE) { return null; }
  return { word: first.word, next: second.word, isSure: second.cost - first.cost >= SURE_MARGIN };
}

// Small letters above or below a word's letter are alternates. A tiny x or ? after one rules it out.
function addAlternates(words, strokes, samples, known) {
  const letters = new Set(words.flatMap((word) => word.cells.flatMap((cell) => cell.lines)));
  const groups = [];
  for (const line of strokes) {
    if (letters.has(line) || line.box.height > 10.5 || line.box.width > 11) { continue; }
    const spot = nearestLetter(words, line.box);
    if (!spot) { continue; }
    const group = groups[groups.length - 1], last = group?.lines[group.lines.length - 1];
    if (group?.word === spot.word && group.isAbove === spot.isAbove && line.index === last.index + 1
      && Math.hypot(line.box.x - last.box.x, line.box.y - last.box.y) < 9) {
      group.lines.push(line);
    } else {
      groups.push({ ...spot, lines: [line] });
    }
  }

  for (const { word, position, lines } of groups) {
    let best = { cost: 0.4 };
    for (let count = 1; count <= Math.min(MAX_LINES, lines.length); count++) {
      const box = joinBoxes(lines.slice(0, count).map((line) => line.box)), rest = lines.slice(count);
      if (Math.max(box.width, box.height) < 3 || rest.some((line) => Math.max(line.box.width, line.box.height) > 4)) { continue; }
      const match = capitals(matchGlyph(lines.slice(0, count), samples));
      const cost = closest(match).distance + 0.05 * rest.length;
      if (cost < best.cost) { best = { cost, match, isMarked: rest.length > 0 }; }
    }
    if (!best.match) { continue; }

    // Prefer a letter that makes a word, if it's nearly as good a match
    const swap = (letter) => word.word.slice(0, position) + letter + word.word.slice(position + 1);
    const raw = closest(best.match);
    const real = closest(best.match, (letter) => letter !== word.word[position] && known.has(swap(letter)));
    const isWord = real.label && real.distance < raw.distance + 0.08;
    const letter = isWord ? real.label : raw.label;
    word.alternates.push({ position, letter, word: isWord ? swap(letter) : null, isMarked: best.isMarked });
  }
}

function nearestLetter(words, box) {
  let nearest = 23, spot = null;
  for (const word of words) {
    word.cells.forEach((cell, position) => {
      const x = box.x - cell.box.x, y = box.y - cell.box.y;
      if (Math.abs(x) < 17 && Math.abs(y) > 5 && Math.abs(y) < 20 && Math.hypot(x, y) < nearest) {
        nearest = Math.hypot(x, y);
        spot = { word, position, isAbove: y < 0 };
      }
    });
  }
  return spot;
}

// An x or ? just after the last cell
function findMark(characters, right, top) {
  const mark = characters.find(({ box }) => box.x > right && box.x < right + 32
    && Math.abs(box.y - top - 26) < 13 && Math.max(box.width, box.height) > 2);
  return mark ? closest(mark.match, (label) => "xX?".includes(label)).label.toLowerCase() : "";
}

function capitals(match) {
  return Object.fromEntries(Object.entries(match).filter(([label]) => /^[A-Z]$/.test(label)));
}
