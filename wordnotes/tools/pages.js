// Loads pages exported from WordNotes or converted from GoodNotes.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { binaryToPage } from "../binary.js";
import { unzip } from "../zip.js";
import { readBoardImage } from "./boards.js";

const PAGE_NAME = /^(?!__MACOSX)(?:.*\/)?page-(\d+)\.(?:svg|ink)$/;

// path: a ZIP from Export Workbook in either format, the folder from unzipping one, or a single page
// Returns { names, loadPage(name) }, with the names of its pages in order
export async function openWorkbook(path) {
  if (statSync(path).isDirectory()) { return workbook(readdirSync(path), (name) => readFileSync(join(path, name)), path); }
  if (path.endsWith(".zip")) {
    const files = await unzip(new Uint8Array(readFileSync(path)));
    return workbook([...files.keys()], (name) => files.get(name), path);
  }
  return { names: [basename(path)], loadPage: () => loadPage(path) };
}

function workbook(files, read, path) {
  const number = (name) => Number(PAGE_NAME.exec(name)[1]);
  const names = files.filter((name) => PAGE_NAME.test(name)).sort((a, b) => number(a) - number(b));
  if (!names.length) { throw new Error(`There are no WordNotes pages in ${path}`); }
  const has = new Set(files.includes("images") ? readdirSync(join(path, "images")).map((name) => `images/${name}`) : files);
  return { names, loadPage: (name) => parsePage(name, read, (file) => has.has(file)) };
}

// A page in a folder. Returns { lines, boards } for readGames.
export function loadPage(path) {
  const folder = dirname(path);
  return parsePage(basename(path), (name) => readFileSync(join(folder, name)));
}

function parsePage(name, read, has) {
  const folder = name.slice(0, name.lastIndexOf("/") + 1);
  const { lines, images } = name.endsWith(".ink") ? parseInk(read(name), folder, has) : parseSvg(new TextDecoder().decode(read(name)), folder);
  const boards = images
    .filter(({ x, width }) => x > 450 && width < 300)    // Leaves out other pictures, and the template in old exports
    .map(({ y, after, href }) => ({ y, after, ...readBoardImage(href.startsWith("data:") ? Buffer.from(href.split(",")[1], "base64") : read(href)) }));
  return { lines, boards };
}

function parseInk(bytes, folder, has) {
  const { images, lines } = binaryToPage(bytes);
  const imageName = (id) => [`${folder}images/${id}.svg`, `${folder}images/${id}.png`].find(has);
  return { lines: lines.map(({ d }) => d), images: images.map((image) => ({ ...image, href: imageName(image.image) })) };
}

function parseSvg(page, folder) {
  const writing = page.slice(page.indexOf('stroke-linecap="round"'));
  const lines = [...writing.matchAll(/<path d="([^"]+)"/g)].map(([, d]) => d);
  const images = [...page.matchAll(/<image href="([^"]*)" x="([^"]*)" y="([^"]*)" width="([^"]*)"[^>]*>/g)].map(([tag, href, x, y, width]) => ({
    href: href.startsWith("data:") ? href : folder + href,
    x: Number(x), y: Number(y), width: Number(width), after: Number(/data-after="(\d+)"/.exec(tag)?.[1] ?? 0),
  }));
  return { lines, images };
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
