// Loads pages exported from Wordnotes or converted from GoodNotes.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";

// Returns { lines, boards } for readGames
export function loadPage(path) {
  const page = readFileSync(path, "utf8");
  const writing = page.slice(page.indexOf('stroke-linecap="round"'));
  const lines = [...writing.matchAll(/<path d="([^"]+)"/g)].map(([, d]) => d);
  const boards = [...page.matchAll(/<image href="([^"]*)" x="([^"]*)" y="([^"]*)" width="([^"]*)"[^>]*>/g)]
    .map(([tag, href, x, y, width]) => ({
      x: Number(x), y: Number(y), width: Number(width), after: Number(/data-after="(\d+)"/.exec(tag)?.[1] ?? 0), svg: readSvg(href, path),
    }))
    .filter(({ x, width }) => x > 450 && width < 300);    // Leaves out other pictures, and the template in old exports
  return { lines, boards };
}

function readSvg(href, path) {
  if (href.startsWith("data:image/svg+xml;base64,")) { return Buffer.from(href.split(",")[1], "base64").toString(); }
  return href.endsWith(".svg") ? readFileSync(join(dirname(path), href), "utf8") : null;
}

export function loadTranscript(path) {
  const games = new Map();
  for (const text of readFileSync(path, "utf8").split(/\n(?==== )/)) {
    const [heading, date, number, answer] = /^=== (\S+), Game (\d), (\S+) ===/.exec(text) ?? [];
    if (!heading) { continue; }
    games.set(`${date} ${number}`, {
      answer, guesses: text.split("\n").filter((line) => /^[A-Z]{5}$/.test(line)),
      words: [...new Set([...text.matchAll(/^Turn \d+: (.*)$/gm)].flatMap(([, words]) => words.split(", ")))],
    });
  }
  return games;
}
