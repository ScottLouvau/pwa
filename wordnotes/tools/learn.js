// Adds letters to tools/reader/samples.js from words that the reader and a transcript agree on, choosing the ones
// least like the samples it already has. Run compare.js first.
//   node tools/learn.js letters-to-add notebook-folder transcript.txt results-folder [notebook transcript results ...]
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { newStroke, shapeOf, matchGlyph } from "./reader/glyphs.js";
import { SAMPLES } from "./reader/samples.js";
import { loadPage, loadTranscript } from "./pages.js";

const MAX_DISTANCE = 0.3;       // Farther than this from its own letter's samples is probably a mistake
const MIN_DISTANCE = 0.06;      // Closer than this adds nothing new

const [perLetter, ...sources] = process.argv.slice(2);
const found = new Map();        // letter -> [{ source, paths, strokes, shape }]
for (let i = 0; i < sources.length; i += 3) {
  const [notebook, transcriptPath, results] = sources.slice(i, i + 3);
  const transcript = loadTranscript(transcriptPath);
  for (const name of readdirSync(results).filter((file) => /^page-\d+\.json$/.test(file))) {
    const { games } = JSON.parse(readFileSync(join(results, name)));
    const { lines } = loadPage(join(notebook, name.replace(".json", ".svg")));
    for (const { date, number, words } of games) {
      const game = transcript.get(`${date} ${number}`);
      for (const { word, isSure, marked, letterLines } of words) {
        if (!game?.words.includes(word) || !isSure || marked) { continue; }
        letterLines.forEach((indexes, position) => {
          if (!indexes.length) { return; }
          const paths = indexes.map((index) => lines[index]), strokes = paths.map(newStroke);
          if (!found.has(word[position])) { found.set(word[position], []); }
          found.get(word[position]).push({ source: `${basename(notebook)} ${name.slice(5, -5)}`, paths, strokes, shape: shapeOf(strokes) });
        });
      }
    }
  }
}

const added = [];
for (const [label, letters] of [...found].sort()) {
  const known = SAMPLES.filter(([other]) => other === label).map(([, , ...paths]) => ({ label, ...shapeOf(paths.map(newStroke)) }));
  for (const letter of letters) { letter.distance = matchGlyph(letter.strokes, known)[label] ?? 1; }
  let count = 0;
  while (count < Number(perLetter)) {
    const [newest] = letters.filter(({ distance }) => distance < MAX_DISTANCE && distance > MIN_DISTANCE).sort((a, b) => b.distance - a.distance);
    if (!newest) { break; }
    added.push([label, newest.source, ...newest.paths]);
    count++;
    // Anything like the one just added is no longer new
    for (const letter of letters) { letter.distance = Math.min(letter.distance, matchGlyph(letter.strokes, [{ label, ...newest.shape }])[label] ?? 1); }
  }
  console.log(`${label}: added ${count} of ${letters.length}`);
}

const path = new URL("./reader/samples.js", import.meta.url);
const text = readFileSync(path, "utf8").trimEnd();
writeFileSync(path, `${text.slice(0, text.lastIndexOf("];"))}${added.map((sample) => `  ${JSON.stringify(sample)},\n`).join("")}];\n`);
