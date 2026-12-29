// Saves the notebook in IndexedDB.
//   pages:  page index -> bytes from pageToBinary
//   images: image id   -> PNG or SVG bytes
import { pageToBinary } from "./binary.js";
import { splitItems } from "./page.js";

let database;

export async function open() {
  const request = indexedDB.open("wordnotes", 2);
  request.onupgradeneeded = ({ oldVersion }) => {
    if (oldVersion === 1) {
      convertPages(request.transaction.objectStore("pages"));
    } else {
      request.result.createObjectStore("pages");
      request.result.createObjectStore("images");
    }
  };
  const blocked = new Promise((resolve, reject) => {
    request.onblocked = () => reject(new Error("Wordnotes is open in another window. Close both, then open it again."));
  });
  database = await Promise.race([finished(request), blocked]);
}

// Before v11, each page was a list of { d, t } or { image, x, y, width, height }.
// If any page fails, the upgrade is canceled and they're all left as they were.
function convertPages(pages) {
  pages.openCursor().onsuccess = ({ target: { result: cursor } }) => {
    if (!cursor) { return; }
    cursor.update(pageToBinary(splitItems(cursor.value)));
    cursor.continue();
  };
}

// Nothing can be saved after this
export function close() {
  database?.close();
  database = null;
}

export async function load() {
  const transaction = database.transaction(["pages", "images"]);
  const images = transaction.objectStore("images");
  const [pages, ids, bytes] = await Promise.all([
    finished(transaction.objectStore("pages").getAll()),
    finished(images.getAllKeys()),
    finished(images.getAll()),
  ]);
  return { pages, images: new Map(ids.map((id, i) => [id, bytes[i]])) };
}

// Add or replace a page along with images it needs: all of it is saved, or none
export function savePageWithImages(index, page, newImages) {
  return write((pages, images) => {
    newImages.forEach((bytes, id) => images.put(bytes, id));
    pages.put(page, index);
  });
}

// Swap in a whole new notebook. If anything fails, the old one is left as it was.
export function replaceAll(newPages, newImages) {
  return write((pages, images) => {
    pages.clear();
    images.clear();
    newPages.forEach((page, index) => pages.put(page, index));
    newImages.forEach((bytes, id) => images.put(bytes, id));
  });
}

export function savePage(index, page) {
  return write((pages) => pages.put(page, index));
}

// Replace every page from this index on, so that later pages move together when one is removed
export function replacePagesFrom(index, newPages) {
  return write((pages) => {
    pages.delete(IDBKeyRange.lowerBound(index));
    newPages.forEach((page, i) => pages.put(page, index + i));
  });
}

export function deleteImages(ids) {
  return write((pages, images) => ids.forEach((id) => images.delete(id)));
}

function write(action) {
  return new Promise((resolve, reject) => {
    if (!database) { throw new Error("Storage is not available"); }
    const transaction = database.transaction(["pages", "images"], "readwrite");
    transaction.oncomplete = () => resolve();
    transaction.onabort = () => reject(transaction.error ?? new Error("The save was interrupted"));
    action(transaction.objectStore("pages"), transaction.objectStore("images"));
  });
}

function finished(request) {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}
