// Converts a GoodNotes notebook to a folder like an unzipped Wordnotes workbook: page-001.svg ... and images/
//   node tools/convert.js "Notebook.goodnotes" output-folder [first-page last-page]
// Pages that are already there are skipped, so it can be stopped and run again.
import { readFileSync, writeFileSync, mkdirSync, existsSync } from "node:fs";
import { createHash } from "node:crypto";
import { join } from "node:path";
import { openGoodNotes } from "./goodnotes.js";
import { pageToSvg } from "../page.js";

const [file, folder, first = 1, last = Infinity] = process.argv.slice(2);
const notebook = openGoodNotes(readFileSync(file));
mkdirSync(join(folder, "images"), { recursive: true });

const round = (number) => Math.round(number * 100) / 100;
let converted = 0, unknown = 0;
for (let page = Number(first); page <= Math.min(Number(last), notebook.pageCount); page++) {
  const path = join(folder, `page-${String(page).padStart(3, "0")}.svg`);
  if (existsSync(path)) { continue; }

  const result = notebook.readPage(page - 1);
  const lines = [], images = [];
  for (const item of result.items) {
    if (item.d) { lines.push(item); continue; }
    images.push({ href: savePicture(item.picture), x: round(item.x), y: round(item.y), width: round(item.width), height: round(item.height), after: lines.length });
  }
  writeFileSync(path, pageToSvg(images, lines));
  converted++;
  unknown += result.unknown;
}
console.log(`${file}: converted ${converted} of ${notebook.pageCount} pages${unknown ? `. ${unknown} strokes couldn't be read.` : ""}`);

// Named by what's in it, so that a picture used twice is saved once
function savePicture(picture) {
  const type = picture[0] === 0xff ? "jpg" : "png";
  const name = `images/${createHash("sha1").update(picture).digest("hex").slice(0, 12)}.${type}`;
  if (!existsSync(join(folder, name))) { writeFileSync(join(folder, name), picture); }
  return name;
}
