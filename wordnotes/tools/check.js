// Prints the words in pages exported from Wordnotes:  node tools/check.js page-001.svg ...
import { readGames, settleDates, formatGames } from "../reader/log.js";
import { loadPage } from "./pages.js";

const paths = process.argv.slice(2);
const pages = paths.map((path) => {
  const { lines, boards } = loadPage(path);
  return readGames(lines, boards);
});
settleDates(pages);
paths.forEach((path, i) => console.log(`\n##### ${path}\n\n${formatGames(pages[i], i + 1) || "No words found."}`));
