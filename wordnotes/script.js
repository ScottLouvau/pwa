import { strokeToPath, countSegments, pageToSvg, PAGE_WIDTH, PAGE_HEIGHT, LINE_WIDTH } from "./ink.js";

const STORAGE_KEY = "wordnotes-pen-test";
const MAX_ZOOM = 8;
const PAN_THRESHOLD = 8;        // Pixels a finger must move before it pans
const PALM_DELAY = 400;         // Ignore new touches for this long after the pen lifts (ms)

const stage = document.getElementById("stage");
const pageCanvas = document.getElementById("page");
const liveCanvas = document.getElementById("live");
const pageContext = pageCanvas.getContext("2d", { alpha: false });
const liveContext = liveCanvas.getContext("2d", { desynchronized: true });
const statsPanel = document.getElementById("stats");
const undoButton = document.getElementById("undo");
const redoButton = document.getElementById("redo");
const predictButton = document.getElementById("predict");

const background = new Image();
let backgroundHref = "./template.png";

// Completed lines, in the order drawn: { d, path, segments }
let lines = [];
let undone = [];

let view = { x: 0, y: 0, scale: 1 };    // Page position within the stage, in CSS pixels
let fitScale = 1;
let bounds = { left: 0, top: 0, width: 0, height: 0 };
let pixelRatio = 1;

let stroke = null;                      // { pointerId, points, predicted, drawn, newestAt, startedAt }
const touches = new Map();              // pointerId -> { x, y }
let drewThisFrame = false;
let drawPending = false;
let frameRequest = 0;
let panning = false;
let penLiftedAt = -Infinity;
let redrawQueued = false;
let usePrediction = true;
let version = "not cached";
let measured = newMeasurements();
let lastFrameAt = 0;

startup();

async function startup() {
  load();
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

  undoButton.addEventListener("click", undo);
  redoButton.addEventListener("click", redo);
  predictButton.addEventListener("click", togglePrediction);
  document.getElementById("clear").addEventListener("click", clearPage);
  document.getElementById("export").addEventListener("click", exportPage);
  document.getElementById("toggle-stats").addEventListener("click", () => {
    statsPanel.hidden = !statsPanel.hidden;
    showStats();
  });

  background.onload = queueRedraw;
  background.src = "./template.png";
  showStats();

  registerServiceWorker();
  // Loaded up front, because sharing must start directly from the tap
  backgroundHref = await toDataUrl("./template.png");
}

// ---- Drawing ----

function resize() {
  bounds = stage.getBoundingClientRect();
  pixelRatio = window.devicePixelRatio || 1;
  for (const canvas of [pageCanvas, liveCanvas]) {
    canvas.width = Math.round(bounds.width * pixelRatio);
    canvas.height = Math.round(bounds.height * pixelRatio);
  }

  fitScale = Math.min(bounds.width / PAGE_WIDTH, bounds.height / PAGE_HEIGHT);
  view.scale = fitScale;
  clampView();
  redraw();
  if (stroke) { stroke.drawn = null; drawLive(); }
}

function usePageCoordinates(context) {
  const scale = view.scale * pixelRatio;
  context.setTransform(scale, 0, 0, scale, view.x * pixelRatio, view.y * pixelRatio);
  context.lineWidth = LINE_WIDTH;
  context.lineCap = "round";
  context.lineJoin = "round";
  context.strokeStyle = "#000";
}

function queueRedraw() {
  if (redrawQueued) { return; }
  redrawQueued = true;
  requestAnimationFrame(redraw);
}

function redraw() {
  redrawQueued = false;
  pageContext.setTransform(1, 0, 0, 1, 0, 0);
  pageContext.fillStyle = "#3a3a3c";
  pageContext.fillRect(0, 0, pageCanvas.width, pageCanvas.height);

  usePageCoordinates(pageContext);
  pageContext.fillStyle = "#fff";
  pageContext.fillRect(0, 0, PAGE_WIDTH, PAGE_HEIGHT);
  if (background.complete && background.naturalWidth) {
    pageContext.drawImage(background, 0, 0, PAGE_WIDTH, PAGE_HEIGHT);
  }
  for (const line of lines) { pageContext.stroke(line.path); }
}

// Redraw only the current line, clearing only the area it covered last time.
function drawLive() {
  usePageCoordinates(liveContext);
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

  let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity;
  for (const [x, y] of points) {
    left = Math.min(left, x); right = Math.max(right, x);
    top = Math.min(top, y); bottom = Math.max(bottom, y);
  }
  stroke.drawn = [left, top, right - left, bottom - top];
}

function clearLive() {
  if (stroke.drawn) {
    const [x, y, width, height] = stroke.drawn;
    const pad = LINE_WIDTH + 2 / view.scale;
    liveContext.clearRect(x - pad, y - pad, width + pad * 2, height + pad * 2);
  }
}

// ---- Pointer input ----

const isPen = (event) => event.pointerType !== "touch";   // A mouse draws too, for desktop testing

function toPage(event) {
  return [
    (event.clientX - bounds.left - view.x) / view.scale,
    (event.clientY - bounds.top - view.y) / view.scale,
  ];
}

function onPointerDown(event) {
  if (isPen(event)) {
    if (event.button === 0 && !stroke) { beginStroke(event); }
  } else if (!stroke && performance.now() - penLiftedAt > PALM_DELAY) {
    capture(event);
    touches.set(event.pointerId, { x: event.clientX, y: event.clientY });
    panning = touches.size > 1;
  }
}

function onPointerMove(event) {
  if (!isPen(event)) {
    if (touches.has(event.pointerId)) { moveTouch(event); }
    return;
  }

  if (!stroke) {
    // The pen is touching but Safari never sent its pointerdown: start the line here instead of losing it
    if (event.pointerType === "pen" && (event.buttons & 1)) {
      measured.recovered++;
      beginStroke(event);
    }
    return;
  }
  if (event.pointerId !== stroke.pointerId) { return; }

  const coalesced = event.getCoalescedEvents?.() ?? [];
  const samples = coalesced.length ? coalesced : [event];
  for (const sample of samples) { stroke.points.push(toPage(sample)); }
  stroke.predicted = usePrediction ? (event.getPredictedEvents?.() ?? []).map(toPage) : [];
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

function onPointerUp(event) {
  if (stroke && event.pointerId === stroke.pointerId) {
    if (event.type === "pointerup") { stroke.points.push(toPage(event)); }
    endStroke();
  } else if (touches.delete(event.pointerId) && touches.size === 0) {
    panning = false;
  }
}

function capture(event) {
  try { stage.setPointerCapture(event.pointerId); } catch { /* The pointer already lifted */ }
}

function beginStroke(event) {
  capture(event);
  touches.clear();    // Anything touching when the pen lands is a resting hand
  panning = false;
  stroke = { pointerId: event.pointerId, points: [toPage(event)], predicted: [], drawn: null, newestAt: event.timeStamp, startedAt: performance.now() };
  drawLive();
  drewThisFrame = false;
  drawPending = false;
  cancelAnimationFrame(frameRequest);
  frameRequest = requestAnimationFrame(onFrame);
}

function endStroke() {
  const startedAt = performance.now();
  const line = toLine(strokeToPath(stroke.points));
  record(measured.fits, performance.now() - startedAt);
  measured.penTime += startedAt - stroke.startedAt;

  lines.push(line);
  undone = [];
  usePageCoordinates(pageContext);
  pageContext.stroke(line.path);
  clearLive();

  stroke = null;
  lastFrameAt = 0;
  penLiftedAt = performance.now();
  changed();
}

// One finger pans, two fingers pan and zoom.
function moveTouch(event) {
  const last = touches.get(event.pointerId);
  const now = { x: event.clientX, y: event.clientY };
  if (!panning && Math.hypot(now.x - last.x, now.y - last.y) < PAN_THRESHOLD) { return; }
  if (!panning) {
    // Start from here, so the page doesn't jump by the threshold
    panning = true;
    touches.set(event.pointerId, now);
    return;
  }

  const other = [...touches].find(([id]) => id !== event.pointerId)?.[1];
  if (other) {
    const oldGap = Math.hypot(last.x - other.x, last.y - other.y) || 1;
    const newGap = Math.hypot(now.x - other.x, now.y - other.y) || 1;
    const scale = Math.min(fitScale * MAX_ZOOM, Math.max(fitScale, view.scale * newGap / oldGap));
    // Keep the page point that was midway between the fingers midway between them
    const oldX = (last.x + other.x) / 2 - bounds.left, oldY = (last.y + other.y) / 2 - bounds.top;
    const newX = (now.x + other.x) / 2 - bounds.left, newY = (now.y + other.y) / 2 - bounds.top;
    view.x = newX - (oldX - view.x) * scale / view.scale;
    view.y = newY - (oldY - view.y) * scale / view.scale;
    view.scale = scale;
  } else {
    view.x += now.x - last.x;
    view.y += now.y - last.y;
  }
  touches.set(event.pointerId, now);
  clampView();
  queueRedraw();
}

function clampView() {
  const clamp = (offset, available, size) =>
    size <= available ? (available - size) / 2 : Math.min(0, Math.max(available - size, offset));
  view.x = clamp(view.x, bounds.width, PAGE_WIDTH * view.scale);
  view.y = clamp(view.y, bounds.height, PAGE_HEIGHT * view.scale);
}

// ---- Commands ----

function toLine(d) {
  return { d, path: new Path2D(d), segments: countSegments(d) };
}

function undo() {
  if (stroke || !lines.length) { return; }
  undone.push(lines.pop());
  redraw();
  changed();
}

function redo() {
  if (stroke || !undone.length) { return; }
  lines.push(undone.pop());
  redraw();
  changed();
}

function togglePrediction() {
  usePrediction = !usePrediction;
  predictButton.textContent = `Predict: ${usePrediction ? "on" : "off"}`;
}

function clearPage() {
  if (!confirm("Erase this test page and reset the measurements?")) { return; }
  lines = [];
  undone = [];
  measured = newMeasurements();
  redraw();
  changed();
}

async function exportPage() {
  const file = new File([pageToSvg(lines.map((line) => line.d), backgroundHref)], "wordnotes-page.svg", { type: "image/svg+xml" });
  if (navigator.canShare?.({ files: [file] })) {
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

async function toDataUrl(url) {
  try {
    const blob = await (await fetch(url)).blob();
    return await new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(reader.result);
      reader.onerror = reject;
      reader.readAsDataURL(blob);
    });
  } catch {
    return url;
  }
}

function changed() {
  undoButton.disabled = !lines.length;
  redoButton.disabled = !undone.length;
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(lines.map((line) => line.d)));
  } catch { /* The test still works without saving */ }
  showStats();
}

function load() {
  try {
    lines = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "[]").map(toLine);
  } catch {
    lines = [];
  }
  undoButton.disabled = !lines.length;
}

// ---- Measurements ----

function newMeasurements() {
  return { samples: 0, predicted: 0, recovered: 0, penTime: 0, delays: [], frames: [], fits: [] };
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

// Runs every frame while the pen is down
function onFrame(now) {
  if (!stroke) { return; }
  if (lastFrameAt) { record(measured.frames, now - lastFrameAt); }
  lastFrameAt = now;
  drewThisFrame = false;
  if (drawPending) { drawMove(); }
  frameRequest = requestAnimationFrame(onFrame);
}

function showStats() {
  if (statsPanel.hidden) { return; }
  const ms = (value) => Number.isNaN(value) ? "-" : `${value.toFixed(1)} ms`;
  const yesNo = (value) => value ? "yes" : "no";
  const segments = lines.reduce((sum, line) => sum + line.segments, 0);
  const bytes = pageToSvg(lines.map((line) => line.d), "template.png").length;
  const frame = percentile(measured.frames, 0.5);
  const installed = matchMedia("(display-mode: standalone)").matches || navigator.standalone;

  const rows = [
    ["Input to drawn, typical", ms(percentile(measured.delays, 0.5))],
    ["Input to drawn, slow 5%", ms(percentile(measured.delays, 0.95))],
    ["Screen updates", frame ? `${Math.round(1000 / frame)} per second` : "-"],
    ["Pen samples", measured.penTime ? `${Math.round(measured.samples * 1000 / measured.penTime)} per second` : "-"],
    ["Predicted points", measured.predicted || "none yet"],
    ["Late pen-downs recovered", measured.recovered],
    ["Curve fit, slow 5%", ms(percentile(measured.fits, 0.95))],
    ["Lines / curves", `${lines.length} / ${segments}`],
    ["Page SVG", `${(bytes / 1000).toFixed(1)} KB`],
    ["Low-latency canvas", yesNo(liveContext.getContextAttributes?.().desynchronized)],
    ["Running as", installed ? "installed app" : "browser tab"],
    ["Secure (HTTPS)", yesNo(window.isSecureContext)],
    ["Version", version],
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

    // Installed apps can stay open for days, so also look for a new release on each return.
    // It downloads in the background and is used the next time the app starts.
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden) { registration.update().catch(() => { /* Offline */ }); }
    });
  } catch (error) {
    console.warn("Offline support is unavailable:", error);
  }
}
