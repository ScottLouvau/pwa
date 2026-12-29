// Compares the words read from every page of a notebook with a transcript, several pages at a time:
//   node tools/compare.js notebook-folder transcript.txt results-folder
// Each page's result is saved as page-001.json. Pages that have one are skipped, so it can be stopped and run again.
import { readdirSync, readFileSync, writeFileSync, existsSync, mkdirSync } from "node:fs";
import { availableParallelism } from "node:os";
import { join } from "node:path";
import { Worker, isMainThread, parentPort, workerData } from "node:worker_threads";
import { readGames, settleDates } from "../reader/log.js";
import { loadPage, loadTranscript } from "./pages.js";

if (isMainThread) { await main(); } else { await work(); }

async function work() {
  parentPort.on("message", (name) => {
    const { notebook, results } = workerData;
    const startedAt = performance.now();
    const { lines, boards } = loadPage(join(notebook, name));
    const games = readGames(lines, boards);
    writeFileSync(join(results, name.replace(".svg", ".json")), JSON.stringify({ strokes: lines.length, time: Math.round(performance.now() - startedAt), games }));
    parentPort.postMessage(name);
  });
  parentPort.postMessage(null);
}

async function main() {
  const [notebook, transcriptPath, results] = process.argv.slice(2);
  mkdirSync(results, { recursive: true });
  const pages = readdirSync(notebook).filter((name) => /^page-\d+\.svg$/.test(name)).sort();
  const waiting = pages.filter((name) => !existsSync(join(results, name.replace(".svg", ".json"))));
  await Promise.all(Array.from({ length: Math.min(waiting.length, availableParallelism()) }, () => new Promise((resolve, reject) => {
    const worker = new Worker(new URL(import.meta.url), { workerData: { notebook, results } });
    worker.on("message", () => {
      const next = waiting.shift();
      if (next) { worker.postMessage(next); } else { worker.terminate().then(resolve); }
    });
    worker.on("error", reject);
  })));

  const summary = summarize(pages, results, loadTranscript(transcriptPath));
  writeFileSync(join(results, "summary.txt"), summary);
  console.log(summary.split("\n\n")[0]);
}

function summarize(pages, results, transcript) {
  const accepted = new Set(readFileSync(new URL("../reader/word-list.js", import.meta.url), "utf8")
    .match(/"[A-Z]+"/g).map((line) => line.slice(1, -1)).join("").match(/.{5}/g));
  const total = { expected: 0, agreed: 0, extra: 0, marked: 0 };
  const seen = new Set(), missing = [], extra = [], dates = [];
  const read = pages.map((name) => JSON.parse(readFileSync(join(results, name.replace(".svg", ".json")))).games);
  settleDates(read);
  for (const [i, name] of pages.entries()) {
    const page = name.slice(5, -4);
    for (const { date, isDateSure, number, words } of read[i]) {
      const key = `${date} ${number}`, game = transcript.get(key);
      if (!game || seen.has(key)) { dates.push(`${page}  ${key}  ${game ? "appears twice" : "isn't in the transcript"}${isDateSure ? "" : " (unsure)"}`); }
      if (!game) { continue; }
      seen.add(key);

      const found = new Set(words.flatMap(({ word, alternates }) => [word, ...alternates.filter((a) => !a.isMarked).map((a) => a.word)]));
      const markedWords = new Set(words.filter((word) => word.marked || word.mark).map(({ word }) => word));
      const expected = game.words.filter((word) => accepted.has(word));
      const missed = expected.filter((word) => !found.has(word)), added = [...found].filter((word) => !game.words.includes(word));
      total.expected += expected.length;
      total.agreed += expected.length - missed.length;
      total.extra += added.length;
      total.marked += added.filter((word) => markedWords.has(word)).length;
      if (missed.length) { missing.push(`${page}  ${key}  ${missed.join(" ")}${added.length ? `   (read instead or as well: ${added.join(" ")})` : ""}`); }
      else if (added.length) { extra.push(`${page}  ${key}  ${added.map((word) => word + (markedWords.has(word) ? "*" : "")).join(" ")}`); }
    }
  }
  const unseen = [...transcript].filter(([key, { words }]) => !seen.has(key) && words.length).map(([key]) => key);
  return [
    `${pages.length} pages. Read ${total.agreed} of the transcript's ${total.expected} words (${(100 * total.agreed / total.expected).toFixed(1)}%)\n`
      + `in the ${seen.size} games found in both. Read ${total.extra} words it doesn't have, ${total.marked} of them marked on the page.`,
    `NOT READ\n${missing.join("\n")}`,
    `NOT IN THE TRANSCRIPT (* = marked x or ?)\n${extra.join("\n")}`,
    `DATES TO CHECK\n${dates.join("\n")}`,
    `GAMES WITH WORDS THAT WEREN'T FOUND\n${unseen.join("\n")}`,
  ].join("\n\n") + "\n";
}
