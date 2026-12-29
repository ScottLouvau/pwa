// Saves the notebook in IndexedDB.
//   pages:  page index -> [{ d } or { image, x, y, width, height }, ...] in the order added
//   images: image id   -> PNG bytes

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

export function savePage(index, items) {
  return write((pages) => pages.put(items, index));
}

export function saveImage(id, bytes) {
  return write((pages, images) => images.put(bytes, id));
}

export function deleteImages(ids) {
  return write((pages, images) => ids.forEach((id) => images.delete(id)));
}

export function reset() {
  return write((pages, images) => {
    pages.clear();
    images.clear();
    pages.put([], 0);
  });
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
