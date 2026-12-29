// Saves the notebook in IndexedDB.
//   pages:  page index -> [{ d, t } or { image, x, y, width, height }, ...] in the order added
//   images: image id   -> PNG or SVG bytes

let database;

export async function open() {
  const request = indexedDB.open("wordnotes", 1);
  request.onupgradeneeded = () => {
    request.result.createObjectStore("pages");
    request.result.createObjectStore("images");
  };
  database = await finished(request);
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
export function savePageWithImages(index, items, newImages) {
  return write((pages, images) => {
    newImages.forEach((bytes, id) => images.put(bytes, id));
    pages.put(items, index);
  });
}

// Swap in a whole new notebook. If anything fails, the old one is left as it was.
export function replaceAll(newPages, newImages) {
  return write((pages, images) => {
    pages.clear();
    images.clear();
    newPages.forEach((items, index) => pages.put(items, index));
    newImages.forEach((bytes, id) => images.put(bytes, id));
  });
}

export function savePage(index, items) {
  return write((pages) => pages.put(items, index));
}

// Replace every page from this index on, so that later pages move together when one is removed
export function replacePagesFrom(index, newPages) {
  return write((pages) => {
    pages.delete(IDBKeyRange.lowerBound(index));
    newPages.forEach((items, i) => pages.put(items, index + i));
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
