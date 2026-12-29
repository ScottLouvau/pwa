// Lists the candidate words in exported pages:  node reader/check.js page-001.svg ...
import { readFileSync } from "node:fs";
import { newStroke, shapeOf } from "./glyphs.js";
import { findWords } from "./words.js";
import { SAMPLES } from "./samples.js";

const WORD_LISTS = ["valid.txt", "answers.txt"].map((name) => new URL(`../../wordle/diy/data/${name}`, import.meta.url));
const wordList = [...new Set(WORD_LISTS.flatMap((url) => readFileSync(url, "utf8").toUpperCase().split(/\s+/)).filter(Boolean))];
const samples = SAMPLES.map(([label, , ...paths]) => ({ label, ...shapeOf(paths.map(newStroke)) }));

for (const file of process.argv.slice(2)) {
  const svg = readFileSync(file, "utf8");
  const writing = svg.slice(svg.indexOf('stroke-linecap="round"'));
  const strokes = [...writing.matchAll(/<path d="([^"]+)"/g)].map(([, path], i) => newStroke(path, i));
  console.log(file);
  for (const { word, isSure, next, mark, alternates } of findWords(strokes, samples, wordList)) {
    const others = alternates.map((a) => `${a.word ?? `${a.letter}?`}${a.isMarked ? " (ruled out)" : ""}`);
    console.log(`  ${[word, ...others].join(", ")}${mark && ` [${mark}]`}${isSure ? "" : `   CHECK: or ${next}?`}`);
  }
}
