// To release: change CACHE_VERSION, then run ./publish
const CACHE_VERSION = "v11";
const CACHE_PREFIX = "wordnotes";

const CACHE_NAME = `${CACHE_PREFIX}-${CACHE_VERSION}`;
const CACHE_URLS = [
  "./",
  "./styles.css",
  "./script.js",
  "./binary.js",
  "./ink.js",
  "./page.js",
  "./png.js",
  "./store.js",
  "./svg.js",
  "./zip.js",
  "./reader/glyphs.js",
  "./reader/log.js",
  "./reader/samples.js",
  "./reader/word-list.js",
  "./reader/words.js",
  "./app.webmanifest",
  "./pwa/icon.svg",
  "./pwa/icon-180x180.png",
  "./pwa/icon-512x512.png",
];

const isLocal = ["localhost", "127.0.0.1"].includes(self.location.hostname);

// Download the whole release first. If any file fails, this worker is discarded and the old one keeps running.
async function install() {
  const cache = await caches.open(CACHE_NAME);
  await cache.addAll(CACHE_URLS.map((url) => new Request(url, { cache: "reload" })));
  await self.skipWaiting();
}

// Only now that the new release is complete, remove this app's older caches.
async function activate() {
  for (const name of await caches.keys()) {
    if (name.startsWith(`${CACHE_PREFIX}-`) && name !== CACHE_NAME) { await caches.delete(name); }
  }
  await self.clients.claim();
}

async function cacheFirst(request) {
  const cache = await caches.open(CACHE_NAME);
  return (await cache.match(request, { ignoreSearch: true })) ?? fetch(request);
}

self.addEventListener("install", (event) => event.waitUntil(install()));
self.addEventListener("activate", (event) => event.waitUntil(activate()));

self.addEventListener("fetch", (event) => {
  // During development, always use the files on disk
  if (!isLocal && event.request.method === "GET") { event.respondWith(cacheFirst(event.request)); }
});

self.addEventListener("message", (event) => {
  if (event.data === "getVersion") { event.source.postMessage(CACHE_VERSION); }
});
