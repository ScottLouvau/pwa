// Prints a game log for every page of a workbook exported from WordNotes, in either format:
//   node tools/game-logs.js WordNotes-2026-12-29-compact.zip > game-logs.txt
// It also takes an unzipped workbook, or pages from Export Page. With several of these, dates are settled across all of them in order.
import { readGames, settleDates, formatGames } from "./reader/log.js";
import { openWorkbook } from "./pages.js";

const paths = process.argv.slice(2);
if (!paths.length) {
  console.error("Usage: node tools/game-logs.js workbook.zip > game-logs.txt");
  process.exit(1);
}

const games = [];
for (const path of paths) {
  const { names, loadPage } = await openWorkbook(path);
  for (const [i, name] of names.entries()) {
    if (process.stderr.isTTY) { process.stderr.write(`\rReading page ${i + 1} of ${names.length}`); }
    const { lines, boards } = loadPage(name);
    games.push(readGames(lines, boards));
  }
  if (process.stderr.isTTY) { process.stderr.write("\r\x1b[K"); }
}
settleDates(games);
console.log(games.map((pageGames, i) => formatGames(pageGames, i + 1)).filter(Boolean).join("\n\n") || "No games found.");
