import {
  strokeToPath, tidyPath, countSegments, pathToPoints, distanceToPoints, movePath, boundsOf, isInside, PAGE_WIDTH, PAGE_HEIGHT, LINE_WIDTH,
} from "./ink.js";
import { pageToBinary, binaryToPage } from "./binary.js";
import { pageToSvg, svgToPage, splitItems, joinItems, drawTemplate, OUTSIDE_COLOR } from "./page.js";
import { convertBoard } from "./board.js";
import { shrinkImage } from "./png.js";
import { SVG_TYPE, readSvg, imageType, decodeImage } from "./svg.js";
import { zip, unzip } from "./zip.js";
import * as store from "./store.js";

// Page layout, in template units (one grid cell is 36)
const MARGIN = 36;                      // Grey space around and between pages
const PAGE_STEP = PAGE_HEIGHT + MARGIN;
const BOARD = { x: 504, width: 180, tops: [36, 612], maxHeight: 540 };
const SNAP = 10;                        // Moved boards this close to their usual spot snap into it

// Touch behavior, in screen pixels and milliseconds
const MAX_ZOOM = 8;
const PAN_THRESHOLD = 8;                // A finger must move this far before it pans
const HOLD_TIME = 500;                  // Press and hold for the Paste menu
const PALM_DELAY = 400;                 // Ignore new touches for this long after the pen lifts
const HOLD_AFTER_PEN = 1500;            // And don't treat a resting hand as press and hold
const MAX_PAUSE = 255;                  // Tenths of a second. Longer pauses between lines are saved as this.
const GLIDE_TIME = 500;                 // Larger glides farther. This matches normal iPad scrolling.
const MAX_SPEED = 10;
const SHORT_SWIPE = 40;                 // Swipes shorter than this only stop the page. They never start a glide.
const SLOW_PAN = 1000;                  // Nor do pans that would take this long or longer to cross the window
const TRACKPAD_PAUSE = 150;             // Trackpad scrolling or zooming has ended after this long without an event
const PULL_TO_ADD = 140;                // Drag this far past the end to add a page
const ERASER_RADIUS = 16;               // On screen, so zooming in erases more precisely
const HANDLE_RADIUS = 9;
const LASSO_SPACING = 2;                // Drop lasso points closer together than this
const LASSO_REACH = 16;                 // A finger this close outside the lasso still moves what's in it
const SELECTION_COLOR = "#0a84ff";

const MAX_BITMAP_PIXELS = 8e6;          // Per page. Zoomed in past this, pages are redrawn from their paths.

// An iPad says it's a Mac, but no Mac has a touch screen
const isMobile = /iPhone|iPad/.test(navigator.userAgent) || (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1);

const element = (id) => document.getElementById(id);
const stage = element("stage");
const pageCanvas = element("page");
const liveCanvas = element("live");
const pageContext = pageCanvas.getContext("2d", { alpha: false });
const liveContext = liveCanvas.getContext("2d", { desynchronized: true });
const menu = element("menu");
const holdMenu = element("hold-menu");
const statsPanel = element("stats");

// Each page is { items, undone, bitmap, inUse, inkSize }, where inkSize is its saved size in bytes without images. Items are in the order added:
//   line:  { d, t, tidy, path, points }, where d is the line as it was written, and only d and t are saved.
//          tidy is d as Stroke Tidy shows it. path and points are for whichever is shown. All three are made when needed.
//          t is the pause before the line, in tenths of a second. It's undefined if unknown.
//   image: { image, x, y, width, height }
// 'undone' holds { item, index } so that redo puts things back exactly where they were.
let pages = [];
const imageBytes = new Map();           // image id -> PNG or SVG bytes
const imageBitmaps = new Map();         // image id -> decoded image, or null while decoding
let lastPage = null;                    // The page most recently written on

let view = { x: 0, y: 0, scale: 0 };    // Screen position of the first page's corner
let pull = 0;                           // How far the finger has dragged past the end
let bounds = { left: 0, top: 0, width: 0, height: 0 };
let pixelRatio = 1;

let stroke = null;                      // { pointerId, page, points, predicted, drawn, newestAt, startedAt, pause }
let eraser = null;                      // { pointerId, at, changed }
let lasso = null;                       // { pointerId, moving, at, points }, with points measured from the first page's corner
let ignoredPen = null;                  // A pen that landed outside the pages
let tool = "pen";                       // Or "erase" or "lasso"
let usePrediction = true;
let useTidy = true;                     // Draw lines without hooks and with loops closed
let penLiftedAt = -Infinity;
let drewThisFrame = false;
let drawPending = false;
let frameRequest = 0;

const touches = new Map();              // pointerId -> { x, y }
let gesture = null;                     // What the current touches are doing
let motion = null;                      // Running animation: (now, elapsed) => keep going?
let motionAt = 0;
let glide = { x: 0, y: 0 };             // Current glide speed, in pixels per millisecond
let selected = null;                    // { page, item } for the image being adjusted, or
                                        // { page, lines, outline, offset } for lines in a lasso. offset is how far they've been dragged.
let trackpadTimer = 0;                  // Nonzero while a trackpad or mouse wheel is scrolling or zooming
let pinchScale = 1;                     // Safari's total for the current trackpad pinch
let redrawQueued = false;
let holdPoint = null;

let version = "not cached";
let measured = newMeasurements();
let lastFrameAt = 0;
let messageTimer = 0;

startup();

async function startup() {
  loadSettings();
  await loadNotebook();
  resize();
  new ResizeObserver(resize).observe(stage);

  stage.addEventListener("pointerdown", onPointerDown);
  stage.addEventListener("pointermove", onPointerMove);
  stage.addEventListener("pointerup", onPointerUp);
  stage.addEventListener("pointercancel", onPointerUp);
  // Stops the iPad's own gestures (text selection, magnifier, Scribble) from taking pen input
  for (const type of ["touchstart", "touchmove"]) {
    stage.addEventListener(type, (event) => event.preventDefault(), { passive: false });
  }
  // On the whole document, so that a pinch over the toolbar or a menu doesn't zoom the browser
  document.addEventListener("wheel", onWheel, { passive: false });
  // Safari on a Mac has its own events for a trackpad pinch. An iPad also sends them for fingers, which are handled as touches.
  if (!isMobile) {
    document.addEventListener("gesturestart", onPinch, { passive: false });
    document.addEventListener("gesturechange", onPinch, { passive: false });
  }
  document.addEventListener("visibilitychange", () => { if (document.hidden) { saveView(); } });
  document.addEventListener("paste", (event) => {
    const file = [...event.clipboardData.files].find((f) => f.type.startsWith("image/"));
    if (file) { pasteImage(null, file).catch(pasteFailed); }    // Browsers don't offer an SVG here
  });
  connectMenu();

  registerServiceWorker();
  navigator.storage?.persist?.().catch(() => { /* Safari may still keep the notebook */ });
  showStats();
}

// ---- Saving and loading ----

async function loadNotebook() {
  try {
    await store.open();
    const saved = await store.load();
    pages = saved.pages.map((bytes) => newPage(toItems(binaryToPage(bytes)), bytes.length));
    for (const [id, bytes] of saved.images) { imageBytes.set(id, bytes); }

    // Remove images that were undone or deleted before the app last closed
    const used = new Set(pages.flatMap((page) => page.items.map((item) => item.image)));
    const unused = [...imageBytes.keys()].filter((id) => !used.has(id));
    unused.forEach((id) => imageBytes.delete(id));
    if (unused.length) { await store.deleteImages(unused); }

    if (!pages.length) {
      pages = [newPage()];
      await store.savePage(0, forStorage(pages[0]));
    }
  } catch (error) {
    if (!pages.length) {
      store.close();    // So that a blank page can't replace one that couldn't be read
      pages = [newPage()];
    }
    saveFailed(error);
  }
}

function newPage(items = [], inkSize = 0) {
  return { items, undone: [], bitmap: null, inUse: false, inkSize };
}

function newLine(d, t) {
  return { d, t, tidy: null, path: null, points: null };
}

const shownPath = (line) => useTidy ? line.tidy ??= tidyPath(line.d) : line.d;
const linePath = (line) => line.path ??= new Path2D(shownPath(line));

// The saved lines don't change, so this works on everything already written. Pages out of view are redrawn when they're next seen.
function toggleTidy() {
  useTidy = !useTidy;
  for (const page of pages) {
    forgetBitmap(page);
    for (const item of [...page.items, ...page.undone.map((entry) => entry.item)]) {
      if (item.d) { item.path = item.points = null; }
    }
  }
  queueRedraw();
  saveSettings();
}

function forStorage(page) {
  const bytes = pageToBinary(splitItems(page.items));
  page.inkSize = bytes.length;
  return bytes;
}

function toItems({ images, lines }) {
  return joinItems({ images, lines: lines.map(({ d, t }) => newLine(d, t)) });
}

function savePage(page) {
  store.savePage(pages.indexOf(page), forStorage(page)).catch(saveFailed);
}

function saveFailed(error) {
  console.error(error);
  alert(`Your notes are NOT being saved: ${error?.message ?? error}\n\nExport the workbook now to keep recent changes.`);
}

function loadSettings() {
  try {
    const settings = JSON.parse(localStorage.getItem("wordnotes-settings") ?? "{}");
    statsPanel.hidden = !settings.diagnostics;
    usePrediction = settings.prediction ?? true;
    useTidy = settings.tidy ?? true;
  } catch { /* Use the defaults */ }
}

function saveSettings() {
  try {
    localStorage.setItem("wordnotes-settings", JSON.stringify({ diagnostics: !statsPanel.hidden, prediction: usePrediction, tidy: useTidy }));
  } catch { /* Not important enough to interrupt */ }
}

// Remember which part of the notebook is at the top left, in page units, so it survives a change of window size
function saveView() {
  if (!view.scale) { return; }
  const place = { x: -view.x / view.scale, y: -view.y / view.scale, zoom: view.scale / fitScale() };
  try { localStorage.setItem("wordnotes-view", JSON.stringify(place)); } catch { /* As above */ }
}

function loadView() {
  try { return JSON.parse(localStorage.getItem("wordnotes-view")); } catch { return null; }
}

// ---- Layout ----

function fitScale() {
  return Math.min(bounds.width / (PAGE_WIDTH + MARGIN * 2), bounds.height / (PAGE_HEIGHT + MARGIN * 2));
}

function resize() {
  const place = view.scale ? { x: -view.x / view.scale, y: -view.y / view.scale, zoom: view.scale / fitScale() } : loadView();
  bounds = stage.getBoundingClientRect();
  if (!bounds.width || !bounds.height) { return; }
  pixelRatio = window.devicePixelRatio || 1;
  for (const canvas of [pageCanvas, liveCanvas]) {
    canvas.width = Math.round(bounds.width * pixelRatio);
    canvas.height = Math.round(bounds.height * pixelRatio);
  }

  view.scale = fitScale() * Math.min(MAX_ZOOM, Math.max(1, place?.zoom || 1));
  view.x = -(place?.x ?? 0) * view.scale;
  view.y = place ? -place.y * view.scale : viewYForPage(pages.length - 1);
  clampView();
  redraw();
  if (stroke) { stroke.drawn = null; drawLive(); }
  if (lasso) { drawLasso(0); }
}

function clampView() {
  const clamp = (offset, available, size) => {
    const margin = MARGIN * view.scale;
    size *= view.scale;
    if (size + margin * 2 <= available) { return (available - size) / 2; }
    return Math.min(margin, Math.max(available - size - margin, offset));
  };
  view.x = clamp(view.x, bounds.width, PAGE_WIDTH);
  view.y = clamp(view.y, bounds.height, pages.length * PAGE_STEP - MARGIN);
}

function viewYForPage(index) {
  return (MARGIN - index * PAGE_STEP) * view.scale;
}

// Where a page's corner is on screen, on a whole device pixel so bitmaps stay sharp
function pageOrigin(index) {
  const snap = (n) => Math.round(n * pixelRatio) / pixelRatio;
  return { x: snap(view.x), y: snap(view.y - pull / 2 + index * PAGE_STEP * view.scale) };
}

function toPage(event, index) {
  const origin = pageOrigin(index);
  return [(event.clientX - bounds.left - origin.x) / view.scale, (event.clientY - bounds.top - origin.y) / view.scale];
}

// The page index under a screen position, or -1
function pageAt(event) {
  const index = Math.floor((event.clientY - bounds.top - view.y + pull / 2) / (PAGE_STEP * view.scale));
  if (index < 0 || index >= pages.length) { return -1; }
  const [x, y] = toPage(event, index);
  return x >= 0 && x <= PAGE_WIDTH && y >= 0 && y <= PAGE_HEIGHT ? index : -1;
}

// The page nearest to a height measured from the first page's corner
function pageNear(y) {
  return Math.max(0, Math.min(pages.length - 1, Math.floor((y + MARGIN / 2) / PAGE_STEP)));
}

function visibleHeight(index) {
  const top = pageOrigin(index).y;
  return Math.max(0, Math.min(bounds.height, top + PAGE_HEIGHT * view.scale) - Math.max(0, top));
}

function visiblePages() {
  const first = Math.max(0, Math.floor(-view.y / (PAGE_STEP * view.scale)));
  const indexes = [];
  for (let i = first; i < pages.length && pageOrigin(i).y < bounds.height; i++) {
    if (visibleHeight(i) > 0) { indexes.push(i); }
  }
  return indexes;
}

// The page that Undo, Redo, Delete Page and Export Page apply to: the one last written on if it's in sight, else the most visible
function currentPage() {
  const visible = visiblePages();
  const last = pages.indexOf(lastPage);
  if (visible.includes(last)) { return last; }
  return visible.reduce((best, i) => visibleHeight(i) > visibleHeight(best) ? i : best, visible[0] ?? pages.length - 1);
}

// ---- Drawing ----

const isMoving = () => motion !== null || pull > 0 || trackpadTimer !== 0 || (gesture?.mode === "pan");

function queueRedraw() {
  if (redrawQueued) { return; }
  redrawQueued = true;
  requestAnimationFrame(() => { if (redrawQueued) { redraw(); } });
}

function redraw() {
  redrawQueued = false;
  pageContext.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
  pageContext.fillStyle = OUTSIDE_COLOR;
  pageContext.fillRect(0, 0, bounds.width, bounds.height);

  const visible = visiblePages();
  for (const index of visible) { drawPage(index); }

  freeMemory(visible[0] - 1, visible[visible.length - 1] + 1);

  if (pull > 0) { drawPullHint(); }
}

// Keep only what's needed to draw the pages in view and one either side.
// Otherwise, scrolling through a long notebook would gradually fill the iPad's memory.
function freeMemory(first, last) {
  const nearby = new Set();
  pages.forEach((page, i) => {
    if (i >= first && i <= last) {
      for (const item of page.items) {
        if (item.image) {
          nearby.add(item.image);
          decodedImage(item.image);    // Decode early, so boards are ready when their page appears
        }
      }
    } else if (page.inUse) {
      forgetBitmap(page);
      for (const item of page.items) {
        if (item.d) { item.path = item.points = null; }
      }
      page.inUse = false;
    }
  });

  for (const [id, bitmap] of imageBitmaps) {
    if (bitmap && !nearby.has(id)) {
      bitmap.close();
      imageBitmaps.delete(id);
    }
  }
  measured.peakMemory = Math.max(measured.peakMemory, drawingMemory());
}

// Safari doesn't report memory use, so add up the large things: 4 bytes for each pixel we hold
function drawingMemory() {
  const images = [pageCanvas, liveCanvas];
  for (const page of pages) { if (page.bitmap) { images.push(page.bitmap.canvas); } }
  for (const bitmap of imageBitmaps.values()) { if (bitmap) { images.push(bitmap); } }
  return images.reduce((sum, { width, height }) => sum + width * height * 4, 0);
}

// What a page's writing and images take up in storage, in bytes
function pageSize(page) {
  let images = 0;
  for (const item of page.items) {
    if (item.image) { images += imageBytes.get(item.image).length; }
  }
  return { ink: page.inkSize, images };
}

function drawPage(index) {
  const page = pages[index];
  page.inUse = true;
  const origin = pageOrigin(index);
  const wanted = view.scale * pixelRatio;
  const scale = Math.min(wanted, Math.sqrt(MAX_BITMAP_PIXELS / (PAGE_WIDTH * PAGE_HEIGHT)));

  // Moving pages are copied from a bitmap, which costs the same however much is written on them
  if (selected?.page !== page && (isMoving() || scale === wanted)) {
    if (!page.bitmap || (!isMoving() && page.bitmap.scale !== scale)) { renderBitmap(page, scale); }
    pageContext.setTransform(1, 0, 0, 1, 0, 0);
    const exact = page.bitmap.scale === wanted;
    const width = exact ? page.bitmap.canvas.width : PAGE_WIDTH * wanted;
    const height = exact ? page.bitmap.canvas.height : PAGE_HEIGHT * wanted;
    pageContext.drawImage(page.bitmap.canvas, Math.round(origin.x * pixelRatio), Math.round(origin.y * pixelRatio), width, height);
    return;
  }

  pageContext.save();
  usePageCoordinates(pageContext, index);
  drawContents(pageContext, page);
  pageContext.restore();
  if (selected?.page === page) {
    if (selected.lines) { drawSelectedLines(index); } else { drawSelection(); }
  }
}

function renderBitmap(page, scale) {
  const canvas = page.bitmap?.canvas ?? document.createElement("canvas");
  canvas.width = Math.round(PAGE_WIDTH * scale);
  canvas.height = Math.round(PAGE_HEIGHT * scale);
  const context = canvas.getContext("2d", { alpha: false });
  context.setTransform(scale, 0, 0, scale, 0, 0);
  drawContents(context, page);
  page.bitmap = { canvas, context, scale };
}

function forgetBitmap(page) {
  if (page.bitmap) { page.bitmap.canvas.width = 0; }    // Safari frees canvas memory sooner this way
  page.bitmap = null;
}

function forgetBitmaps() {
  pages.forEach(forgetBitmap);
}

function setPen(context) {
  context.lineWidth = LINE_WIDTH;
  context.lineCap = "round";
  context.lineJoin = "round";
  context.strokeStyle = "#000";
}

// Set up a context to draw in page units, clipped to the page. Call between save() and restore().
function usePageCoordinates(context, index) {
  const origin = pageOrigin(index);
  const scale = view.scale * pixelRatio;
  context.setTransform(scale, 0, 0, scale, origin.x * pixelRatio, origin.y * pixelRatio);
  context.beginPath();
  context.rect(0, 0, PAGE_WIDTH, PAGE_HEIGHT);
  context.clip();
  setPen(context);
}

function drawContents(context, page) {
  drawTemplate(context);

  // Images go under all of the writing
  context.imageSmoothingQuality = "high";
  for (const item of page.items) {
    const bitmap = item.image && decodedImage(item.image);
    if (bitmap) { context.drawImage(bitmap, item.x, item.y, item.width, item.height); }
  }
  setPen(context);
  for (const item of page.items) {
    if (item.d && !selected?.lines?.has(item)) { context.stroke(linePath(item)); }
  }
}

function decodedImage(id) {
  if (!imageBitmaps.has(id)) {
    imageBitmaps.set(id, null);
    decodeImage(imageBytes.get(id)).then((bitmap) => {
      imageBitmaps.set(id, bitmap);
      pages.filter((page) => page.items.some((item) => item.image === id)).forEach(forgetBitmap);
      queueRedraw();
    }, (error) => console.error("Could not show an image:", error));
  }
  return imageBitmaps.get(id);
}

function drawPullHint() {
  const ready = pull >= PULL_TO_ADD;
  const bottom = pageOrigin(pages.length - 1).y + PAGE_HEIGHT * view.scale;
  pageContext.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
  pageContext.fillStyle = ready ? "#fff" : "#aaa";
  pageContext.font = "16px Arial, sans-serif";
  pageContext.textAlign = "center";
  pageContext.textBaseline = "middle";
  pageContext.fillText(ready ? `Release to add page ${pages.length + 1}` : "Pull up to add a page", bounds.width / 2, Math.min(bottom + 28, bounds.height - 14));
}

// Redraw only the current line, clearing only the area it covered last time.
function drawLive() {
  liveContext.save();
  usePageCoordinates(liveContext, pages.indexOf(stroke.page));
  clearLive();

  const points = stroke.points.concat(stroke.predicted);
  liveContext.beginPath();
  liveContext.moveTo(...points[0]);
  for (let i = 1; i < points.length - 1; i++) {
    const [x, y] = points[i], [nextX, nextY] = points[i + 1];
    liveContext.quadraticCurveTo(x, y, (x + nextX) / 2, (y + nextY) / 2);
  }
  const end = points[points.length - 1];
  liveContext.lineTo(end[0] + (points.length === 1 ? 0.1 : 0), end[1]);
  liveContext.stroke();
  liveContext.restore();

  const { left, top, right, bottom } = boundsOf(points);
  stroke.drawn = [left, top, right - left, bottom - top];
}

function clearLive() {
  if (!stroke.drawn) { return; }
  const [x, y, width, height] = stroke.drawn;
  const pad = LINE_WIDTH + 2 / view.scale;
  liveContext.clearRect(x - pad, y - pad, width + pad * 2, height + pad * 2);
}

// ---- Pointer input ----

const isPen = (event) => event.pointerType !== "touch";   // A mouse draws too, for desktop testing
const isPenBusy = () => Boolean(stroke || eraser || lasso);

function onPointerDown(event) {
  closeMenus();
  if (isPen(event)) {
    if (event.button === 0 && !isPenBusy()) { penDown(event); }
  } else if (!isPenBusy() && performance.now() - penLiftedAt > PALM_DELAY) {
    touchDown(event);
  }
}

function onPointerMove(event) {
  if (!isPen(event)) {
    if (touches.has(event.pointerId)) { touchMove(event); }
  } else if (stroke?.pointerId === event.pointerId) {
    penMove(event);
  } else if (eraser?.pointerId === event.pointerId) {
    eraseTo(event);
  } else if (lasso?.pointerId === event.pointerId) {
    lassoTo(event);
  } else if (!isPenBusy() && ignoredPen !== event.pointerId && event.pointerType === "pen" && (event.buttons & 1)) {
    // The pen is touching but Safari never sent its pointerdown: start here instead of losing the line
    measured.recovered++;
    penDown(event);
  }
}

function onPointerUp(event) {
  if (stroke?.pointerId === event.pointerId) {
    if (event.type === "pointerup") { stroke.points.push(toPage(event, pages.indexOf(stroke.page))); }
    endStroke();
  } else if (eraser?.pointerId === event.pointerId) {
    endErase();
  } else if (lasso?.pointerId === event.pointerId) {
    endLasso();
  } else if (ignoredPen === event.pointerId) {
    ignoredPen = null;
  } else if (touches.has(event.pointerId)) {
    touchUp(event);
  }
}

function capture(event) {
  try { stage.setPointerCapture(event.pointerId); } catch { /* The pointer already lifted */ }
}

// ---- Pen ----

function penDown(event) {
  capture(event);
  // Anything touching when the pen lands is a resting hand
  endTouches();
  stopMotion();
  pull = 0;
  const moving = tool === "lasso" && isInLasso(event, 0);
  if (!moving) { select(null); }
  if (redrawQueued) { redraw(); }

  if (tool === "lasso") {
    lasso = { pointerId: event.pointerId, moving, at: { x: event.clientX, y: event.clientY }, points: [toPage(event, 0)] };
    return;
  }

  if (tool === "erase") {
    eraser = { pointerId: event.pointerId, at: null, changed: new Set() };
    eraseTo(event);
    return;
  }

  const index = pageAt(event);
  if (index < 0) {
    ignoredPen = event.pointerId;
    return;
  }
  stroke = {
    pointerId: event.pointerId, page: pages[index], points: [toPage(event, index)], predicted: [],
    drawn: null, newestAt: event.timeStamp, startedAt: performance.now(), pause: pauseSincePen(),
  };
  drawLive();
  drewThisFrame = false;
  drawPending = false;
  cancelAnimationFrame(frameRequest);
  frameRequest = requestAnimationFrame(onFrame);
}

// Tenths of a second since the pen last lifted
function pauseSincePen() {
  return Math.min(MAX_PAUSE, Math.round((performance.now() - penLiftedAt) / 100));
}

function penMove(event) {
  const index = pages.indexOf(stroke.page);
  const coalesced = event.getCoalescedEvents?.() ?? [];
  const samples = coalesced.length ? coalesced : [event];
  for (const sample of samples) { stroke.points.push(toPage(sample, index)); }
  stroke.predicted = usePrediction ? (event.getPredictedEvents?.() ?? []).map((e) => toPage(e, index)) : [];
  stroke.newestAt = samples[samples.length - 1].timeStamp;

  // Draw right away, but only once per frame: a low-latency canvas queues every extra draw in memory
  if (drewThisFrame) {
    drawPending = true;
  } else {
    drawMove();
  }

  measured.samples += samples.length;
  measured.predicted = Math.max(measured.predicted, stroke.predicted.length);
}

function drawMove() {
  drawPending = false;
  drewThisFrame = true;
  drawLive();
  record(measured.delays, performance.now() - stroke.newestAt);
}

// Runs every frame while the pen is down
function onFrame(now) {
  if (!stroke) { return; }
  if (lastFrameAt) { record(measured.frames, now - lastFrameAt); }
  lastFrameAt = now;
  drewThisFrame = false;
  if (drawPending) { drawMove(); }
  frameRequest = requestAnimationFrame(onFrame);
}

function endStroke() {
  const startedAt = performance.now();
  const { page } = stroke;
  const index = pages.indexOf(page);
  const line = newLine(strokeToPath(stroke.points), stroke.pause);
  record(measured.fits, performance.now() - startedAt);
  measured.penTime += startedAt - stroke.startedAt;

  page.items.push(line);
  page.undone = [];
  page.bitmap?.context.stroke(linePath(line));

  pageContext.save();
  usePageCoordinates(pageContext, index);
  pageContext.stroke(linePath(line));
  pageContext.restore();

  liveContext.save();
  usePageCoordinates(liveContext, index);
  clearLive();
  liveContext.restore();

  stroke = null;
  lastFrameAt = 0;
  penLiftedAt = performance.now();
  lastPage = page;
  savePage(page);
  showStats();
}

// ---- Eraser ----

function eraseTo(event) {
  const coalesced = event.getCoalescedEvents?.() ?? [];
  for (const sample of coalesced.length ? coalesced : [event]) {
    // Fill in between samples, so a fast swipe doesn't skip over lines
    const to = { clientX: sample.clientX, clientY: sample.clientY };
    const from = eraser.at ?? to;
    const steps = Math.max(1, Math.ceil(Math.hypot(to.clientX - from.clientX, to.clientY - from.clientY) / ERASER_RADIUS));
    for (let i = 1; i <= steps; i++) {
      eraseAt({
        clientX: from.clientX + (to.clientX - from.clientX) * i / steps,
        clientY: from.clientY + (to.clientY - from.clientY) * i / steps,
      });
    }
    eraser.at = to;
  }
  drawEraser();
}

function eraseAt(position) {
  const index = pageAt(position);
  if (index < 0) { return; }
  const page = pages[index];
  const point = toPage(position, index);
  const reach = ERASER_RADIUS / view.scale + LINE_WIDTH / 2;

  for (let i = page.items.length - 1; i >= 0; i--) {
    const item = page.items[i];
    if (!item.d) { continue; }    // Images are only removed with their own button
    if (distanceToPoints(point, linePoints(item)) <= reach) {
      removeItem(page, i);
      eraser.changed.add(page);
      queueRedraw();
    }
  }
}

function drawEraser() {
  clearEraser();
  const x = eraser.at.clientX - bounds.left, y = eraser.at.clientY - bounds.top;
  liveContext.beginPath();
  liveContext.arc(x, y, ERASER_RADIUS, 0, Math.PI * 2);
  liveContext.fillStyle = "rgba(255, 255, 255, 0.6)";
  liveContext.fill();
  liveContext.lineWidth = 1.5;
  liveContext.strokeStyle = "#b3261e";
  liveContext.stroke();
  eraser.drawn = [x, y];
}

function clearEraser() {
  liveContext.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
  if (!eraser.drawn) { return; }
  const [x, y] = eraser.drawn, size = ERASER_RADIUS + 3;
  liveContext.clearRect(x - size, y - size, size * 2, size * 2);
}

function endErase() {
  clearEraser();
  for (const page of eraser.changed) {
    savePage(page);
    lastPage = page;
  }
  eraser = null;
  penLiftedAt = performance.now();
  showStats();
}

// ---- Lasso ----

function lassoTo(event) {
  if (lasso.moving) {
    moveLines(event.clientX - lasso.at.x, event.clientY - lasso.at.y);
    lasso.at = { x: event.clientX, y: event.clientY };
    return;
  }

  const { points } = lasso;
  const from = points.length - 1;
  const coalesced = event.getCoalescedEvents?.() ?? [];
  for (const sample of coalesced.length ? coalesced : [event]) {
    const [x, y] = toPage(sample, 0);
    const [lastX, lastY] = points[points.length - 1];
    if (Math.hypot(x - lastX, y - lastY) * view.scale >= LASSO_SPACING) { points.push([x, y]); }
  }
  if (points.length > from + 1) { drawLasso(from); }
}

function endLasso() {
  const { moving, points } = lasso;
  lasso = null;
  penLiftedAt = performance.now();
  if (moving) {
    dropLines();
    return;
  }

  liveContext.setTransform(1, 0, 0, 1, 0, 0);
  liveContext.clearRect(0, 0, liveCanvas.width, liveCanvas.height);

  // It may have started in the space around a page, so go by where the middle of it is
  const { top, bottom } = boundsOf(points);
  const index = pageNear((top + bottom) / 2);
  const page = pages[index];
  const outline = points.map(([x, y]) => [x, y - index * PAGE_STEP]);
  const lines = page.items.filter((item) => item.d && linePoints(item).every((point) => isInside(point, outline)));
  if (lines.length) { selectLines(page, lines, outline); }
}

function selectLines(page, lines, outline) {
  lastPage = page;
  select({ page, lines: new Set(lines), outline, offset: { x: 0, y: 0 } });
}

// Whether a screen position is in the lasso, or within 'reach' pixels of it
function isInLasso(position, reach) {
  if (!selected?.lines) { return false; }
  const { page, outline } = selected;
  const point = toPage(position, pages.indexOf(page));
  return isInside(point, outline) || distanceToPoints(point, [...outline, outline[0]]) * view.scale < reach;
}

function moveLines(dx, dy) {
  if (!selected?.lines) { return; }
  selected.offset.x += dx / view.scale;
  selected.offset.y += dy / view.scale;
  queueRedraw();
}

function dropLines() {
  if (!selected?.lines) { return; }
  const { page, lines, outline, offset } = selected;
  const [dx, dy] = limitMove(lines, offset.x, offset.y);
  selected.offset = { x: 0, y: 0 };
  queueRedraw();
  if (!dx && !dy) { return; }

  for (const line of lines) { Object.assign(line, newLine(movePath(line.d, dx, dy), line.t)); }
  selected.outline = moveOutline(outline, dx, dy);
  lastPage = page;
  savePage(page);
}

// Paste the lines in the lasso on whichever page was pressed, and select them there instead
function pasteCopy(position) {
  closeMenus();
  if (!selected?.lines) { return; }
  const index = pageNear(toPage(position, 0)[1]);
  const page = pages[index];
  const [x, y] = toPage(position, index);
  const { left, top, right, bottom } = linesBounds(selected.lines);
  const [dx, dy] = limitMove(selected.lines, x - (left + right) / 2, y - (top + bottom) / 2);

  const copies = [...selected.lines].map((line) => newLine(movePath(line.d, dx, dy)));
  page.items.push(...copies);
  page.undone = [];
  selectLines(page, copies, moveOutline(selected.outline, dx, dy));
  savePage(page);
  showStats();
}

// Shorten a move that would take lines off the page, and round it as paths are, so lines stay in step
function limitMove(lines, dx, dy) {
  const { left, top, right, bottom } = linesBounds(lines);
  const limit = (move, start, end, size) => Math.max(Math.min(0, -start), Math.min(Math.max(0, size - end), move));
  const round = (n) => Math.round(n * 10) / 10;
  return [round(limit(dx, left, right, PAGE_WIDTH)), round(limit(dy, top, bottom, PAGE_HEIGHT))];
}

const linePoints = (line) => line.points ??= pathToPoints(shownPath(line));
const linesBounds = (lines) => boundsOf([...lines].flatMap(linePoints));
const moveOutline = (outline, dx, dy) => outline.map(([x, y]) => [x + dx, y + dy]);

// Draw the part of the lasso from this point on
function drawLasso(from) {
  if (lasso.moving) { return; }
  liveContext.save();
  traceOutline(liveContext, 0, lasso.points.slice(from));
  liveContext.stroke();
  liveContext.restore();
}

function drawSelectedLines(index) {
  const { lines, outline, offset } = selected;
  pageContext.save();
  usePageCoordinates(pageContext, index);
  pageContext.translate(offset.x, offset.y);
  pageContext.strokeStyle = SELECTION_COLOR;
  for (const line of lines) { pageContext.stroke(linePath(line)); }
  pageContext.restore();

  pageContext.save();
  traceOutline(pageContext, index, moveOutline(outline, offset.x, offset.y));
  pageContext.closePath();
  pageContext.setLineDash([6, 5]);
  pageContext.stroke();
  pageContext.restore();
}

// Not clipped to the page, because a lasso can go around writing at its edge
function traceOutline(context, index, points) {
  const origin = pageOrigin(index);
  context.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
  context.lineWidth = 1.5;
  context.lineCap = "round";
  context.lineJoin = "round";
  context.strokeStyle = SELECTION_COLOR;
  context.beginPath();
  for (const [x, y] of points) { context.lineTo(origin.x + x * view.scale, origin.y + y * view.scale); }
}

// ---- Touch: pan, zoom, press and hold, adjust what's selected ----

function touchDown(event) {
  capture(event);
  const at = { x: event.clientX, y: event.clientY };
  touches.set(event.pointerId, at);

  if (touches.size === 1) {
    const wasGliding = motion !== null;
    const carried = { ...glide };
    stopMotion();
    gesture = { mode: null, start: at, startedAt: event.timeStamp, trail: [], carried, wasGliding, holdTimer: 0 };
    // With a lasso, a copy may be wanted right away
    if (!wasGliding && (selected?.lines || performance.now() - penLiftedAt > HOLD_AFTER_PEN)) {
      gesture.holdTimer = setTimeout(() => showHoldMenu(at), HOLD_TIME);
    }
  } else if (gesture) {
    clearTimeout(gesture.holdTimer);
    finishAdjusting();
    gesture.mode = "pan";
    gesture.trail = [];
  }
}

function touchMove(event) {
  const last = touches.get(event.pointerId);
  const now = { x: event.clientX, y: event.clientY };
  if (!gesture || gesture.mode === "held") { return; }

  if (gesture.mode === null) {
    if (Math.hypot(now.x - last.x, now.y - last.y) < PAN_THRESHOLD) { return; }
    // Start moving from here, so the page doesn't jump by the threshold
    clearTimeout(gesture.holdTimer);
    gesture.mode = selectionActionAt(gesture.start) ?? "pan";
    touches.set(event.pointerId, now);
    return;
  }

  const dx = now.x - last.x, dy = now.y - last.y;
  const other = [...touches].find(([id]) => id !== event.pointerId)?.[1];
  touches.set(event.pointerId, now);

  if (gesture.mode === "move" || gesture.mode === "resize") {
    adjustSelection(dx, dy);
  } else if (other) {
    zoom(last, now, other);
  } else {
    gesture.trail.push({ at: event.timeStamp, dx, dy });
    panBy(dx, dy);
  }
  queueRedraw();
}

function touchUp(event) {
  touches.delete(event.pointerId);
  if (!gesture) { return; }
  if (touches.size > 0) {
    gesture.trail = [];
    return;
  }

  const ended = gesture;
  clearTimeout(ended.holdTimer);
  finishAdjusting();
  gesture = null;

  if (ended.mode === "pan") {
    if (pull >= PULL_TO_ADD && event.type === "pointerup") {
      pull = 0;
      addPage();
    } else if (pull > 0) {
      settlePull();
    } else {
      const length = Math.hypot(event.clientX - ended.start.x, event.clientY - ended.start.y);
      startGlide(ended, event.timeStamp, length);
    }
  } else if (ended.mode === null && !ended.wasGliding && event.type === "pointerup") {
    selectAt(ended.start);
  }
  queueRedraw();
}

function endTouches() {
  if (gesture) {
    clearTimeout(gesture.holdTimer);
    finishAdjusting();
    if (gesture.mode === "pan") { queueRedraw(); }
  }
  touches.clear();
  gesture = null;
}

function panBy(dx, dy) {
  if (pull > 0 && dy > 0) {
    const used = Math.min(pull, dy);
    pull -= used;
    dy -= used;
  }
  view.x += dx;
  view.y += dy;
  const wanted = view.y;
  clampView();
  if (dy < 0 && view.y > wanted) { pull += view.y - wanted; }
}

function zoom(last, now, other) {
  const oldGap = Math.hypot(last.x - other.x, last.y - other.y) || 1;
  const newGap = Math.hypot(now.x - other.x, now.y - other.y) || 1;
  // Keep the point that was midway between the fingers midway between them
  const middle = (at) => ({ x: (at.x + other.x) / 2, y: (at.y + other.y) / 2 });
  zoomBy(newGap / oldGap, middle(last), middle(now));
}

// Zoom so that what was at one screen position ends up at another
function zoomBy(factor, from, to) {
  pull = 0;
  const scale = Math.min(fitScale() * MAX_ZOOM, Math.max(fitScale(), view.scale * factor));
  view.x = to.x - bounds.left - (from.x - bounds.left - view.x) * scale / view.scale;
  view.y = to.y - bounds.top - (from.y - bounds.top - view.y) * scale / view.scale;
  view.scale = scale;
  clampView();
}

// ---- Trackpad and mouse wheel ----

// If the browser itself is zoomed in, let it handle the trackpad so that it can be zoomed back out
const isBrowserZoomed = () => window.visualViewport?.scale > 1.01;

// macOS keeps sending these after a fast swipe, slowing down until they stop or the trackpad is touched, so there's no need for a glide
function onWheel(event) {
  if (isBrowserZoomed()) { return; }
  const isPinch = event.ctrlKey;    // How Chrome reports a trackpad pinch
  const isOverStage = stage.contains(event.target);
  if (!isOverStage && !isPinch) { return; }    // The menu can scroll
  event.preventDefault();
  if (!isOverStage || !startTrackpad()) { return; }

  if (isPinch) {
    const at = { x: event.clientX, y: event.clientY };
    zoomBy(Math.exp(-event.deltaY / 100), at, at);
  } else {
    panBy(-event.deltaX, -event.deltaY);
    pull = 0;    // Nothing says when the fingers lift, so pulling to add a page is only for touch
  }
}

function onPinch(event) {
  if (isBrowserZoomed()) {
    pinchScale = event.scale;
    return;
  }
  event.preventDefault();
  const factor = event.type === "gesturestart" ? 1 : event.scale / pinchScale;
  pinchScale = event.scale;
  if (!stage.contains(event.target) || !startTrackpad()) { return; }
  const at = { x: event.clientX, y: event.clientY };
  zoomBy(factor, at, at);
}

// Returns false if the page can't move now, because something is being drawn or touched
function startTrackpad() {
  if (isPenBusy() || gesture) { return false; }
  closeMenus();
  stopMotion();
  clearTimeout(trackpadTimer);
  trackpadTimer = setTimeout(endTrackpad, TRACKPAD_PAUSE);
  queueRedraw();
  return true;
}

function endTrackpad() {
  trackpadTimer = 0;
  queueRedraw();    // At full sharpness
  saveView();
  showStats();
}

// ---- Motion ----

function animate(step) {
  const starting = motion === null;
  motion = step;
  motionAt = performance.now();
  if (starting) { requestAnimationFrame(moveFrame); }
}

function moveFrame(now) {
  if (!motion) { return; }
  const elapsed = Math.min(50, Math.max(0, now - motionAt));
  motionAt = now;
  if (motion(elapsed)) {
    requestAnimationFrame(moveFrame);
    redraw();
  } else {
    stopMotion();
    saveView();
    showStats();
  }
}

function stopMotion() {
  if (motion) { queueRedraw(); }    // Redraw at full sharpness
  motion = null;
  glide = { x: 0, y: 0 };
}

function startGlide(ended, liftedAt, length) {
  const recent = ended.trail.filter((move) => liftedAt - move.at < 80);
  const speed = { x: 0, y: 0 };
  if (recent.length > 1) {
    // The first move covers time before the window, so measure from it to the last
    const span = Math.max(8, recent[recent.length - 1].at - recent[0].at);
    for (const move of recent.slice(1)) { speed.x += move.dx / span; speed.y += move.dy / span; }
  }

  const slow = bounds.height / SLOW_PAN;
  const swipeSpeed = Math.hypot(speed.x, speed.y);
  if (length < SHORT_SWIPE || swipeSpeed <= slow) {
    saveView();
    showStats();
    return;
  }
  // Just above slow, glide only a little, reaching the full amount at twice that speed
  const strength = Math.min(1, swipeSpeed / slow - 1);
  speed.x *= strength;
  speed.y *= strength;

  // Swiping again while still gliding the same way builds up speed
  if (liftedAt - ended.startedAt < 300 && speed.x * ended.carried.x + speed.y * ended.carried.y > 0) {
    speed.x += ended.carried.x;
    speed.y += ended.carried.y;
  }

  const limit = Math.min(1, MAX_SPEED / Math.hypot(speed.x, speed.y));
  glide = { x: speed.x * limit, y: speed.y * limit };

  animate((elapsed) => {
    const slowed = Math.exp(-elapsed / GLIDE_TIME);
    const travel = GLIDE_TIME * (1 - slowed);
    const wanted = { x: view.x + glide.x * travel, y: view.y + glide.y * travel };
    view.x = wanted.x;
    view.y = wanted.y;
    clampView();
    glide.x = view.x === wanted.x ? glide.x * slowed : 0;
    glide.y = view.y === wanted.y ? glide.y * slowed : 0;
    return Math.hypot(glide.x, glide.y) > 0.015;
  });
}

function settlePull() {
  animate((elapsed) => {
    pull *= Math.exp(-elapsed / 60);
    if (pull < 0.5) { pull = 0; }
    return pull > 0;
  });
}

function scrollToPage(index) {
  const from = view.y;
  const target = viewYForPage(index);
  let progress = 0;
  animate((elapsed) => {
    progress = Math.min(1, progress + elapsed / 300);
    view.y = from + (target - from) * (1 - (1 - progress) ** 3);
    clampView();
    return progress < 1;
  });
}

// ---- Images ----

async function pasteFromClipboard(position) {
  closeMenus();
  try {
    if (!navigator.clipboard?.read) { throw new Error("this browser doesn't allow it"); }
    for (const item of await navigator.clipboard.read()) {
      const type = item.types.find((t) => t.startsWith("image/") && t !== SVG_TYPE);
      const svg = item.types.includes(SVG_TYPE) ? await (await item.getType(SVG_TYPE)).text() : "";
      if (await pasteImage(svg, type && await item.getType(type), position)) { return; }
    }
    showMessage("There's no image on the clipboard");
  } catch (error) {
    pasteFailed(error);
  }
}

function pasteFailed(error) {
  if (error.name !== "NotAllowedError") { showMessage(`Couldn't paste: ${error.message}`); }
}

// Use the SVG if there's a good one, or else the other image, as an SVG if it's a Wordle board. Returns whether there was either.
async function pasteImage(svg, blob, position) {
  const image = (svg && readSvg(svg)) || (blob && (await convertBoard(blob) ?? await shrinkImage(blob)));
  if (image) { placeImage(image, position); }
  return Boolean(image);
}

// Put the image in the first open board spot on the page that was pressed, or else the last page
function placeImage(image, position) {
  const id = nextImageId();
  imageBytes.set(id, image.bytes);

  const pressed = position ? pageAt(position) : -1;
  const index = pressed >= 0 ? pressed : pages.length - 1;
  const page = pages[index];

  const scale = Math.min(BOARD.width / image.width, BOARD.maxHeight / image.height);
  const item = { image: id, x: BOARD.x, y: 0, width: image.width * scale, height: image.height * scale };
  const isOpen = (top) => !page.items.some((other) => other.image
    && other.y < top + item.height && other.y + other.height > top
    && other.x < item.x + item.width && other.x + other.width > item.x);
  item.y = BOARD.tops.find(isOpen) ?? (pressed >= 0 ? toPage(position, index)[1] : BOARD.tops[1]);
  keepOnPage(item);

  page.items.push(item);
  page.undone = [];
  lastPage = page;
  store.savePageWithImages(index, forStorage(page), new Map([[id, image.bytes]])).catch(saveFailed);
  select({ page, item });
  if (!visiblePages().includes(index)) { scrollToPage(index); }
  queueRedraw();
  showStats();
}

function nextImageId() {
  let highest = 0;
  for (const id of imageBytes.keys()) { highest = Math.max(highest, id); }
  return highest + 1;
}

function keepOnPage(item) {
  const round = (n) => Math.round(n * 100) / 100;
  item.width = round(item.width);
  item.height = round(item.height);
  item.x = round(Math.max(0, Math.min(PAGE_WIDTH - item.width, item.x)));
  item.y = round(Math.max(0, Math.min(PAGE_HEIGHT - item.height, item.y)));
}

function select(selection) {
  const target = (s) => s?.item ?? s?.lines;
  if (target(selected) === target(selection)) { return; }
  if (selected) { forgetBitmap(selected.page); }
  selected = selection;
  queueRedraw();
}

function selectAt(start) {
  const action = selectionActionAt(start);
  if (action === "move" && selected.lines) { return; }
  if (action === "delete") {
    const { page, item } = selected;
    select(null);
    removeItem(page, page.items.indexOf(item));
    savePage(page);
    lastPage = page;
    return;
  }

  const position = { clientX: start.x, clientY: start.y };
  const index = pageAt(position);
  if (index < 0) { select(null); return; }
  const [x, y] = toPage(position, index);
  const item = pages[index].items.findLast((i) => i.image && x >= i.x && x <= i.x + i.width && y >= i.y && y <= i.y + i.height);
  select(item ? { page: pages[index], item } : null);
}

function selectionCorners() {
  const { page, item } = selected;
  const origin = pageOrigin(pages.indexOf(page));
  return {
    left: origin.x + item.x * view.scale, right: origin.x + (item.x + item.width) * view.scale,
    top: origin.y + item.y * view.scale, bottom: origin.y + (item.y + item.height) * view.scale,
  };
}

// What a touch at this place does to what's selected, if anything
function selectionActionAt(start) {
  if (!selected) { return null; }
  if (selected.lines) { return isInLasso({ clientX: start.x, clientY: start.y }, LASSO_REACH) ? "move" : null; }
  const x = start.x - bounds.left, y = start.y - bounds.top;
  const { left, top, right, bottom } = selectionCorners();
  if (Math.hypot(x - right, y - bottom) < 24) { return "resize"; }
  if (Math.hypot(x - right, y - top) < 24) { return "delete"; }
  return x >= left && x <= right && y >= top && y <= bottom ? "move" : null;
}

function adjustSelection(dx, dy) {
  if (!selected) { return; }
  if (selected.lines) {
    moveLines(dx, dy);
    return;
  }
  const { item } = selected;
  if (gesture.mode === "move") {
    item.x += dx / view.scale;
    item.y += dy / view.scale;
  } else {
    const shape = item.height / item.width;
    // Follow the finger along the diagonal, stopping at the page edges
    const grow = (dx + dy * shape) / (1 + shape * shape) / view.scale;
    item.width = Math.max(36, Math.min(item.width + grow, PAGE_WIDTH - item.x, (PAGE_HEIGHT - item.y) / shape));
    item.height = item.width * shape;
  }
}

function finishAdjusting() {
  if (gesture?.mode !== "move" && gesture?.mode !== "resize") { return; }
  if (!selected || selected.lines) {
    gesture.mode = "held";
    dropLines();
    return;
  }
  const { page, item } = selected;
  const near = (a, b) => Math.abs(a - b) < SNAP;
  const top = BOARD.tops.find((t) => near(item.y, t));
  if (near(item.x, BOARD.x) && top !== undefined) {
    item.x = BOARD.x;
    item.y = top;
    if (near(item.width, BOARD.width)) {
      item.height *= BOARD.width / item.width;
      item.width = BOARD.width;
    }
  }
  keepOnPage(item);
  gesture.mode = "held";
  savePage(page);
  queueRedraw();
}

function drawSelection() {
  const { left, top, right, bottom } = selectionCorners();
  pageContext.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
  pageContext.strokeStyle = "#0a84ff";
  pageContext.lineWidth = 2;
  pageContext.strokeRect(left, top, right - left, bottom - top);

  const handle = (x, y, color) => {
    pageContext.beginPath();
    pageContext.arc(x, y, HANDLE_RADIUS, 0, Math.PI * 2);
    pageContext.fillStyle = color;
    pageContext.fill();
    pageContext.strokeStyle = "#fff";
    pageContext.stroke();
  };
  handle(right, bottom, "#0a84ff");
  handle(right, top, "#b3261e");
  pageContext.beginPath();
  for (const side of [-1, 1]) {
    pageContext.moveTo(right - 3.5, top - 3.5 * side);
    pageContext.lineTo(right + 3.5, top + 3.5 * side);
  }
  pageContext.stroke();
}

// ---- Commands ----

function connectMenu() {
  const command = (id, action) => element(id).addEventListener("click", () => {
    closeMenus();
    action();
  });

  element("menu-button").addEventListener("click", () => {
    holdMenu.hidden = true;
    menu.hidden = !menu.hidden;
    updateMenu();
  });
  // These leave the menu open, to undo several lines in a row
  element("undo").addEventListener("click", undo);
  element("redo").addEventListener("click", redo);

  command("add-page", addPage);
  command("go-to-page", goToPage);
  command("delete-page", deletePage);
  command("import", () => element("import-file").click());
  command("export-page", exportPage);
  command("export-workbook", () => element("export-dialog").showModal());
  // Shared directly from these taps, because Safari doesn't allow it any later
  element("export-compact").addEventListener("click", () => exportWorkbook(true));
  element("export-svg").addEventListener("click", () => exportWorkbook(false));
  command("reset", resetWorkbook);
  command("predict", () => { usePrediction = !usePrediction; saveSettings(); });
  command("tidy", toggleTidy);
  command("diagnostics", () => { statsPanel.hidden = !statsPanel.hidden; saveSettings(); showStats(); });
  element("page-cancel").addEventListener("click", () => element("page-dialog").close());
  command("erase", () => toggleTool("erase"));
  command("lasso", () => toggleTool("lasso"));
  // On iPad, accepting any image type (even SVG) adds a menu with Photo Library and Take Photo.
  // Accepting only general types goes straight to Files. importFile checks what was chosen.
  if (navigator.maxTouchPoints > 0) { element("import-file").accept = "application/zip,text/xml,application/octet-stream"; }
  element("import-file").addEventListener("change", (event) => {
    const [file] = event.target.files;
    event.target.value = "";    // So the same file can be chosen again
    if (file) { importFile(file); }
  });
  element("paste").addEventListener("click", () => pasteFromClipboard(null));
  element("hold-copy").addEventListener("click", () => pasteCopy(holdPoint));
  element("hold-paste").addEventListener("click", () => pasteFromClipboard(holdPoint));
}

function toggleTool(name) {
  tool = tool === name ? "pen" : name;
  for (const id of ["erase", "lasso"]) { element(id).setAttribute("aria-pressed", tool === id); }
  if (selected?.lines) { select(null); }
}

function updateMenu() {
  const page = pages[currentPage()];
  element("undo").disabled = !page.items.length;
  element("redo").disabled = !page.undone.length;
  element("predict").textContent = `Pen Prediction: ${usePrediction ? "On" : "Off"}`;
  element("tidy").textContent = `Stroke Tidy: ${useTidy ? "On" : "Off"}`;
  element("diagnostics").textContent = statsPanel.hidden ? "Show Diagnostics" : "Hide Diagnostics";
}

function closeMenus() {
  menu.hidden = true;
  holdMenu.hidden = true;
}

function showHoldMenu(at) {
  if (!gesture || gesture.mode !== null) { return; }
  gesture.mode = "held";
  holdPoint = { clientX: at.x, clientY: at.y };
  element("hold-copy").hidden = !selected?.lines;
  holdMenu.hidden = false;
  const { width, height } = holdMenu.getBoundingClientRect();
  holdMenu.style.left = `${Math.max(8, Math.min(innerWidth - width - 8, at.x - width / 2))}px`;
  holdMenu.style.top = `${Math.max(8, at.y - height - 24)}px`;
}

function removeItem(page, index) {
  const [item] = page.items.splice(index, 1);
  page.undone.push({ item, index });
  forgetBitmap(page);
}

function undo() {
  const page = pages[currentPage()];
  if (isPenBusy() || !page.items.length) { return; }
  select(null);
  removeItem(page, page.items.length - 1);
  itemsChanged(page);
}

function redo() {
  const page = pages[currentPage()];
  if (isPenBusy() || !page.undone.length) { return; }
  const { item, index } = page.undone.pop();
  page.items.splice(index, 0, item);
  forgetBitmap(page);
  itemsChanged(page);
}

function itemsChanged(page) {
  lastPage = page;
  savePage(page);
  queueRedraw();
  updateMenu();
  showStats();
}

function addPage() {
  const page = newPage();
  pages.push(page);
  savePage(page);
  select(null);
  scrollToPage(pages.length - 1);
  showStats();
}

async function deletePage() {
  const index = currentPage();
  const page = pages[index];
  const effect = pages.length === 1 ? "You'll be left with one blank page. " : "";
  if (!confirm(`Delete page ${index + 1} of ${pages.length}? ${effect}This can't be undone.\n\nUse Export Page first if you want to keep a copy.`)) { return; }

  const later = pages.slice(index + 1);
  if (pages.length === 1) { later.push(newPage()); }
  try {
    await store.replacePagesFrom(index, later.map(forStorage));
  } catch (error) {
    alert(`The page wasn't deleted: ${error.message}`);
    return;
  }

  // Its images are removed from storage the next time the app starts
  stopMotion();
  select(null);
  forgetBitmap(page);
  pages.splice(index, pages.length, ...later);
  if (lastPage === page) { lastPage = null; }
  clampView();
  saveView();
  queueRedraw();
  showStats();
}

function goToPage() {
  const dialog = element("page-dialog");
  const input = element("page-number");
  dialog.querySelector("label").textContent = `Go to page (1 to ${pages.length})`;
  input.max = pages.length;
  input.value = "";
  dialog.returnValue = "";
  dialog.onclose = () => {
    const number = Math.round(Number(input.value));
    if (dialog.returnValue !== "go" || !number) { return; }
    stopMotion();
    view.y = viewYForPage(Math.max(1, Math.min(pages.length, number)) - 1);
    clampView();
    saveView();
    queueRedraw();
    showStats();
  };
  dialog.showModal();
}

async function resetWorkbook() {
  const count = pages.length === 1 ? "the only page" : `all ${pages.length} pages`;
  if (!confirm(`Erase ${count}? This can't be undone.\n\nUse Export Workbook first if you want to keep a copy.`)) { return; }
  try {
    await store.replaceAll([forStorage(newPage())], new Map());
  } catch (error) {
    alert(`Nothing was erased: ${error.message}`);
    return;
  }
  measured = newMeasurements();
  showNotebook([newPage()], new Map());
}

// Replace what's on screen. The caller has already saved it.
function showNotebook(newPages, newImages) {
  stopMotion();
  forgetBitmaps();
  selected = null;
  lastPage = null;
  pages = newPages;
  imageBytes.clear();
  newImages.forEach((bytes, id) => imageBytes.set(id, bytes));
  imageBitmaps.forEach((bitmap) => bitmap?.close());
  imageBitmaps.clear();
  view = { x: 0, y: 0, scale: fitScale() };
  view.y = viewYForPage(pages.length - 1);
  clampView();
  saveView();
  queueRedraw();
  showStats();
}

// ---- Import ----

async function importFile(file) {
  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    const isZip = bytes[0] === 0x50 && bytes[1] === 0x4B;    // "PK"
    if (isZip) {
      await importWorkbook(file.name, bytes);
    } else {
      await importPage(bytes);
    }
  } catch (error) {
    console.error(error);
    alert(`Couldn't import ${file.name}: ${error.message}.\n\nYour workbook hasn't changed.`);
  }
}

async function importPage(bytes) {
  const images = new Map();
  const items = readPage(bytes, images, nextImageId(), fromDataUrl);
  const page = newPage(items);
  await store.savePageWithImages(pages.length, forStorage(page), images);

  images.forEach((data, id) => imageBytes.set(id, data));
  pages.push(page);
  select(null);
  scrollToPage(pages.length - 1);
  showStats();
}

async function importWorkbook(name, bytes) {
  const files = await unzip(bytes);
  // The pages may be inside a folder, if the export was unpacked and zipped again
  const found = [...files.keys()].map((path) => /^(?!__MACOSX)(.*\/)?page-(\d+)\.(svg|ink)$/.exec(path)).filter(Boolean);
  found.sort((a, b) => a[2] - b[2]);
  if (!found.length) { throw new Error("there are no WordNotes pages in it"); }
  if (found.some((match, i) => Number(match[2]) !== i + 1)) { throw new Error("some of its pages are missing"); }

  const images = new Map();
  const newPages = found.map(([path, folder = "", , type]) => {
    const bytes = files.get(path);
    if (type === "svg") {
      const findImage = (href) => href.startsWith("data:") ? fromDataUrl(href) : files.get(folder + href);
      return newPage(readPage(bytes, images, images.size + 1, findImage));
    }
    const findImage = ({ image }) => files.get(`${folder}images/${image}.svg`) ?? files.get(`${folder}images/${image}.png`);
    return newPage(addImages(binaryToPage(bytes), images, images.size + 1, findImage));
  });

  const count = (n) => n === 1 ? "1 page" : `${n} pages`;
  const question = `Replace your whole workbook (${count(pages.length)}) with ${name} (${count(newPages.length)})?`;
  if (!confirm(`${question}\n\nThis can't be undone. Use Export Workbook first if you want to keep what you have now.`)) { return; }

  await store.replaceAll(newPages.map(forStorage), images);
  showNotebook(newPages, images);
}

// Turn an exported SVG into page items, adding its images to 'images' with ids from 'nextId' up
function readPage(bytes, images, nextId, findImage) {
  return addImages(svgToPage(new TextDecoder().decode(bytes)), images, nextId, ({ href }) => findImage(href));
}

function addImages(page, images, nextId, findImage) {
  const boards = page.images.map((board) => {
    const data = findImage(board);
    if (!imageType(data)) { throw new Error("an image in it is missing or damaged"); }
    images.set(nextId, data);
    const { x, y, width, height, after } = board;
    return { image: nextId++, x, y, width, height, after };
  });
  return toItems({ images: boards, lines: page.lines });
}

function fromDataUrl(url) {
  const [type, data] = url.split(",");
  return ["data:image/png;base64", `data:${SVG_TYPE};base64`].includes(type) ? Uint8Array.from(atob(data), (c) => c.charCodeAt(0)) : null;
}

// ---- Export ----

function toSvg(page, imageHref) {
  const { images, lines } = splitItems(page.items);
  return pageToSvg(images.map((image) => ({ ...image, href: imageHref(image.image) })), lines);
}

// One file that contains its own images, so it still works after being moved
function exportPage() {
  const index = currentPage();
  const svg = toSvg(pages[index], (id) => toDataUrl(imageBytes.get(id)));
  saveFile(new File([svg], `WordNotes-${fileDate(new Date())}-page${pageNumber(index)}.svg`, { type: "image/svg+xml" }));
}

// A ZIP with a file for each page, in the binary format or as an SVG, and one for each board
function exportWorkbook(isCompact) {
  element("export-dialog").close();
  const encoder = new TextEncoder();
  const used = new Set(pages.flatMap((page) => page.items.map((item) => item.image)));
  const imageName = (id) => `images/${id}.${imageType(imageBytes.get(id)) === SVG_TYPE ? "svg" : "png"}`;
  const files = [
    ...[...imageBytes].filter(([id]) => used.has(id)).map(([id, bytes]) => ({ name: imageName(id), bytes })),
    ...pages.map((page, i) => ({
      name: `page-${pageNumber(i)}.${isCompact ? "ink" : "svg"}`,
      bytes: isCompact ? pageToBinary(splitItems(page.items)) : encoder.encode(toSvg(page, imageName)),
    })),
  ];
  const now = new Date();
  saveFile(new File(zip(files, now), `WordNotes-${fileDate(now)}${isCompact ? "-compact" : ""}.zip`, { type: "application/zip" }));
}

const fileDate = (now) => [now.getFullYear(), now.getMonth() + 1, now.getDate()].map((n) => String(n).padStart(2, "0")).join("-");

const pageNumber = (index) => String(index + 1).padStart(3, "0");

function toDataUrl(bytes) {
  let text = "";
  for (let i = 0; i < bytes.length; i += 8192) { text += String.fromCharCode(...bytes.subarray(i, i + 8192)); }
  return `data:${imageType(bytes)};base64,${btoa(text)}`;
}

// Share on an iPad or iPhone, and download everywhere else
async function saveFile(file) {
  if (isMobile && navigator.canShare?.({ files: [file] })) {
    try {
      await navigator.share({ files: [file] });
    } catch (error) {
      if (error.name !== "AbortError") { alert(`Export failed: ${error.message}`); }
    }
    return;
  }

  const link = document.createElement("a");
  link.href = URL.createObjectURL(file);
  link.download = file.name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 60000);
}

function showMessage(text) {
  const message = element("message");
  message.textContent = text;
  message.hidden = false;
  clearTimeout(messageTimer);
  messageTimer = setTimeout(() => { message.hidden = true; }, 3000);
}

// ---- Diagnostics ----

function newMeasurements() {
  return { samples: 0, predicted: 0, recovered: 0, penTime: 0, peakMemory: 0, delays: [], frames: [], fits: [] };
}

function record(list, value) {
  list.push(value);
  if (list.length > 500) { list.shift(); }
}

function percentile(list, fraction) {
  if (!list.length) { return NaN; }
  const sorted = [...list].sort((a, b) => a - b);
  return sorted[Math.floor((sorted.length - 1) * fraction)];
}

function showStats() {
  if (statsPanel.hidden) { return; }
  const number = (value, digits) => Number.isFinite(value) ? value.toFixed(digits) : "-";
  const group = (values, unit, digits = 1) => `${values.map((value) => number(value, digits)).join(" / ")} ${unit}`;
  const sizes = ({ ink, images }, divisor, unit, digits) => group([ink / divisor, images / divisor, (ink + images) / divisor], unit, digits);
  const index = currentPage();
  const page = pages[index];
  const lines = page.items.filter((item) => item.d);
  const segments = lines.reduce((sum, line) => sum + countSegments(line.d), 0);
  const book = { ink: 0, images: 0 };
  for (const { ink, images } of pages.map(pageSize)) { book.ink += ink; book.images += images; }
  const { delays, frames, fits, samples, penTime } = measured;
  const installed = matchMedia("(display-mode: standalone)").matches || navigator.standalone;

  const rows = [
    ["Page", `${index + 1} of ${pages.length}`],
    ["Lines / Curves", `${lines.length} / ${segments}`],
    ["Page Size (Ink / Image / Total)", sizes(pageSize(page), 1e3, "KB")],
    ["Book Size (Ink / Image / Total)", sizes(book, 1e6, "MB", 2)],
    ["Drawing Memory (Now / Peak)", group([drawingMemory() / 1e6, measured.peakMemory / 1e6], "MB")],
    ["", ""],
    ["Draw Latency (Typical / P95)", group([percentile(delays, 0.5), percentile(delays, 0.95)], "ms")],
    ["Refresh Rate (Screen / Pen)", group([1000 / percentile(frames, 0.5), samples * 1000 / penTime], "Hz", 0)],
    ["Curve Fit P95", `${number(percentile(fits, 0.95), 1)} ms`],
    ["Predicted Points", measured.predicted],
    ["Late Pen-Downs", measured.recovered],
    ["", ""],
    ["Version / Running As", `${version} / ${installed ? "app" : "browser tab"}`],
  ];
  statsPanel.replaceChildren(...rows.flatMap(([name, value]) => {
    const term = document.createElement("dt");
    const detail = document.createElement("dd");
    term.textContent = name;
    detail.textContent = value;
    return [term, detail];
  }));
}

// ---- Offline and updates ----

async function registerServiceWorker() {
  if (!("serviceWorker" in navigator)) { return; }
  navigator.serviceWorker.addEventListener("message", (event) => {
    version = event.data;
    showStats();
  });

  try {
    const registration = await navigator.serviceWorker.register("./service-worker.js", { updateViaCache: "none" });
    (await navigator.serviceWorker.ready).active.postMessage("getVersion");

    registration.update().catch(() => { /* Offline */ });
    // Installed apps can stay open for days, so also look for a new release on each return.
    // It downloads in the background and is used the next time the app starts.
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden) { registration.update().catch(() => { /* Offline */ }); }
    });
  } catch (error) {
    console.warn("Offline support is unavailable:", error);
  }
}
