// Turns raw pen samples into a few cubic Bezier segments, and those into a compact SVG path.
// All coordinates are template units: the page is 756 x 1188.

export const PAGE_WIDTH = 756;
export const PAGE_HEIGHT = 1188;
export const LINE_WIDTH = 1.8;

const FIT_TOLERANCE = 0.35;   // Farthest a fitted curve may be from the samples
const MIN_SPACING = 0.15;     // Drop samples closer together than this
const TANGENT_SPAN = 0.8;     // Measure line direction over at least this distance
const MAX_HOOK = 4;           // Trim at most this much from each end of a line,
const MAX_HOOK_PART = 0.4;    // and at most this part of its length
const HOOK_TURN = 0.5;        // A hook turns by more than 60 degrees (this is the cosine)
const HOOK_REACH = 0.9;       // and stays this close to the rest of the line, so it's mostly hidden by it.
const MAX_BACK_REACH = 1.6;   // One that doubles back (turns by more than 120 degrees) may reach this far,
const BACK_REACH_PART = 0.08; // but only this part of the line's length, to keep the short side of a checkmark
const PRECISION = 10;         // Path coordinates are rounded to 1/PRECISION

const sub = (a, b) => [a[0] - b[0], a[1] - b[1]];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1];
const along = (p, dir, length) => [p[0] + dir[0] * length, p[1] + dir[1] * length];
const distance = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);

// Convert samples [[x, y], ...] to an SVG path 'd' string.
export function strokeToPath(samples) {
  const points = clean(samples);
  if (points.length < 2) { return dotPath(samples[0]); }

  const last = points.length - 1;
  const segments = [];
  fit(points, 0, last, direction(points, 0, last), direction(points, last, 0), segments);
  return segmentsToPath(segments);
}

export function countSegments(path) {
  // Each cubic segment is six numbers, after the two in the 'M'
  const curves = path.split("c")[1];
  return curves ? curves.match(/-?(\d+\.?\d*|\.\d+)/g).length / 6 : 1;
}

// A path's numbers in units of 1/PRECISION: its start, then six for each curve. A dot is only a start.
export function pathToIntegers(path) {
  const [start, curves = ""] = path.split("c");
  const integers = (text) => (text.match(/-?(\d+\.?\d*|\.\d+)/g) ?? []).map((n) => Math.round(n * PRECISION));
  return [...integers(start).slice(0, 2), ...integers(curves)];
}

export function integersToPath(integers) {
  const start = "M" + join(integers.slice(0, 2));
  return start + (integers.length > 2 ? "c" + join(integers.slice(2)) : "h.1");
}

// Points along a path from strokeToPath, close enough together to test what touches it
export function pathToPoints(path) {
  const numbers = path.match(/-?(\d+\.?\d*|\.\d+)/g).map(Number);
  let at = [numbers[0], numbers[1]];
  const points = [at];
  if (!path.includes("c")) { return points; }

  for (let i = 2; i < numbers.length; i += 6) {
    const [x1, y1, x2, y2, x3, y3] = numbers.slice(i, i + 6);
    const [x, y] = at;
    const curve = [at, [x + x1, y + y1], [x + x2, y + y2], [x + x3, y + y3]];
    for (let step = 1; step <= 8; step++) { points.push(evaluate(curve, step / 8)); }
    at = curve[3];
  }
  return points;
}

// Distance from a point to a line drawn through 'points'
export function distanceToPoints(point, points) {
  let nearest = distance(point, points[0]);
  for (let i = 1; i < points.length; i++) {
    const a = points[i - 1], d = sub(points[i], a);
    const lengthSquared = dot(d, d);
    const t = lengthSquared ? Math.min(1, Math.max(0, dot(sub(point, a), d) / lengthSquared)) : 0;
    nearest = Math.min(nearest, distance(point, along(a, d, t)));
  }
  return nearest;
}

// The same path somewhere else. Only its start changes, because the rest is relative to that.
export function movePath(path, dx, dy) {
  const [, start, rest] = /^M([-\d. ]+)(.*)$/.exec(path);
  const [x, y] = start.match(/-?(\d+\.?\d*|\.\d+)/g).map(Number);
  return "M" + join([Math.round((x + dx) * PRECISION), Math.round((y + dy) * PRECISION)]) + rest;
}

export function boundsOf(points) {
  let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity;
  for (const [x, y] of points) {
    left = Math.min(left, x); right = Math.max(right, x);
    top = Math.min(top, y); bottom = Math.max(bottom, y);
  }
  return { left, top, right, bottom };
}

// Whether a point is inside a loop, which is closed with a straight line if its ends don't meet.
// Counts turns around the point, so parts of the loop that overlap are still inside.
export function isInside([x, y], loop) {
  let turns = 0;
  let [ax, ay] = loop[loop.length - 1];
  for (const [bx, by] of loop) {
    if ((ay <= y) !== (by <= y)) {
      const side = (bx - ax) * (y - ay) - (x - ax) * (by - ay);
      if (by > ay && side > 0) { turns++; }
      if (by < ay && side < 0) { turns--; }
    }
    ax = bx; ay = by;
  }
  return turns !== 0;
}

// Remove near-duplicate samples and hooks, then lightly average neighbors to hide sensor jitter.
function clean(samples) {
  let kept = [samples[0]];
  for (const p of samples) {
    if (distance(p, kept[kept.length - 1]) >= MIN_SPACING) { kept.push(p); }
  }
  kept = trimHook(trimHook(kept).reverse()).reverse();

  return kept.map((p, i) => {
    if (i === 0 || i === kept.length - 1) { return p; }
    const a = kept[i - 1], b = kept[i + 1];
    return [(a[0] + 2 * p[0] + b[0]) / 4, (a[1] + 2 * p[1] + b[1]) / 4];
  });
}

// Remove the small hook the pen makes at the end of a line as it lifts (or lands, if 'points' is reversed).
// Round caps would turn it into a bump. A short end that reaches away from the line is meant to be there,
// like the edges of a square bracket.
function trimHook(points) {
  let total = 0;
  for (let i = 1; i < points.length; i++) { total += distance(points[i], points[i - 1]); }
  const allowed = Math.min(MAX_HOOK, total * MAX_HOOK_PART);
  const backReach = Math.max(HOOK_REACH, Math.min(MAX_BACK_REACH, total * BACK_REACH_PART));
  const last = points.length - 1;

  // Cut at the farthest turn that leaves only a hook after it, because a hook can have several turns
  let end = last, length = 0;
  for (let i = last - 1; i > 0; i--) {
    length += distance(points[i], points[i + 1]);
    if (length > allowed) { break; }
    const straightness = -dot(direction(points, i, 0), direction(points, i, last));
    if (straightness >= HOOK_TURN) { continue; }
    const reach = straightness < -HOOK_TURN ? backReach : HOOK_REACH;
    const rest = points.slice(0, i + 1);
    if (points.slice(i + 1).every((p) => distanceToPoints(p, rest) <= reach)) { end = i; }
  }
  return points.slice(0, end + 1);
}

// Unit vector leaving points[from] toward points[to]
function direction(points, from, to) {
  const step = Math.sign(to - from);
  let i = from + step;
  while (i !== to && distance(points[i], points[from]) < TANGENT_SPAN) { i += step; }
  const d = sub(points[i], points[from]);
  const length = Math.hypot(...d) || 1;
  return [d[0] / length, d[1] / length];
}

// Schneider's algorithm: fit one cubic; if it's too far off, split at the worst sample and recurse.
function fit(points, first, last, startDir, endDir, out) {
  if (last - first === 1) {
    const third = distance(points[first], points[last]) / 3;
    out.push([points[first], along(points[first], startDir, third), along(points[last], endDir, third), points[last]]);
    return;
  }

  const u = [0];
  for (let i = first + 1; i <= last; i++) { u.push(u[u.length - 1] + distance(points[i], points[i - 1])); }
  const total = u[u.length - 1];
  for (let i = 0; i < u.length; i++) { u[i] /= total; }

  let worst = first + 1;
  for (let pass = 0; pass < 5; pass++) {
    const curve = solve(points, first, last, u, startDir, endDir);
    let worstError = 0;
    for (let i = first + 1; i < last; i++) {
      const error = distance(evaluate(curve, u[i - first]), points[i]);
      if (error > worstError) { worstError = error; worst = i; }
    }

    if (worstError <= FIT_TOLERANCE) { out.push(curve); return; }
    if (worstError > FIT_TOLERANCE * 8) { break; }
    for (let i = first + 1; i < last; i++) { u[i - first] = refine(curve, points[i], u[i - first]); }
  }

  let before = direction(points, worst, first);
  let after = direction(points, worst, last);
  if (dot(before, after) < -0.5) {
    // Not a sharp corner, so share one tangent to keep the join smooth
    const d = sub(before, after);
    const length = Math.hypot(...d);
    before = [d[0] / length, d[1] / length];
    after = [-before[0], -before[1]];
  }
  fit(points, first, worst, startDir, before, out);
  fit(points, worst, last, after, endDir, out);
}

// Least-squares handle lengths for a cubic with fixed ends and directions
function solve(points, first, last, u, startDir, endDir) {
  const p0 = points[first], p3 = points[last];
  let c00 = 0, c01 = 0, c11 = 0, x0 = 0, x1 = 0;
  for (let i = first; i <= last; i++) {
    const t = u[i - first], s = 1 - t;
    const b0 = s * s * s, b1 = 3 * t * s * s, b2 = 3 * t * t * s, b3 = t * t * t;
    const a0 = [startDir[0] * b1, startDir[1] * b1];
    const a1 = [endDir[0] * b2, endDir[1] * b2];
    const rest = [
      points[i][0] - p0[0] * (b0 + b1) - p3[0] * (b2 + b3),
      points[i][1] - p0[1] * (b0 + b1) - p3[1] * (b2 + b3),
    ];
    c00 += dot(a0, a0); c01 += dot(a0, a1); c11 += dot(a1, a1);
    x0 += dot(a0, rest); x1 += dot(a1, rest);
  }

  const chord = distance(p0, p3);
  const det = c00 * c11 - c01 * c01;
  let start = (x0 * c11 - x1 * c01) / det;
  let end = (c00 * x1 - c01 * x0) / det;
  const usable = (n) => n > chord * 0.001 && n < chord * 3 + 5;   // Also false for NaN
  if (!usable(start) || !usable(end)) { start = end = chord / 3; }
  return [p0, along(p0, startDir, start), along(p3, endDir, end), p3];
}

function evaluate(c, t) {
  const s = 1 - t;
  const b0 = s * s * s, b1 = 3 * t * s * s, b2 = 3 * t * t * s, b3 = t * t * t;
  return [0, 1].map((k) => b0 * c[0][k] + b1 * c[1][k] + b2 * c[2][k] + b3 * c[3][k]);
}

// One Newton step toward the curve position nearest to the sample
function refine(c, point, t) {
  const s = 1 - t;
  const offset = sub(evaluate(c, t), point);
  const d1 = [0, 1].map((k) => 3 * (s * s * (c[1][k] - c[0][k]) + 2 * s * t * (c[2][k] - c[1][k]) + t * t * (c[3][k] - c[2][k])));
  const d2 = [0, 1].map((k) => 6 * (s * (c[2][k] - 2 * c[1][k] + c[0][k]) + t * (c[3][k] - 2 * c[2][k] + c[1][k])));
  const slope = dot(d1, d1) + dot(offset, d2);
  if (Math.abs(slope) < 1e-9) { return t; }
  return Math.min(1, Math.max(0, t - dot(offset, d1) / slope));
}

function segmentsToPath(segments) {
  const round = (p) => [Math.round(p[0] * PRECISION), Math.round(p[1] * PRECISION)];
  let at = round(segments[0][0]);
  const numbers = [...at];
  for (const [, c1, c2, end] of segments) {
    const next = round(end);
    // Relative to the rounded start, so rounding never accumulates
    numbers.push(...sub(round(c1), at), ...sub(round(c2), at), ...sub(next, at));
    at = next;
  }
  return integersToPath(numbers);
}

// A tap: a tiny line that round caps turn into a dot
function dotPath(p) {
  return integersToPath([Math.round(p[0] * PRECISION), Math.round(p[1] * PRECISION)]);
}

// Numbers are separated only where they'd run together: "1.5.2-3" is 1.5, .2, -3
function join(integers) {
  let text = "", last = "";
  for (const n of integers) {
    const s = String(n / PRECISION).replace(/^(-?)0\./, "$1.");
    const isSeparate = text === "" || s[0] === "-" || (s[0] === "." && last.includes("."));
    text += isSeparate ? s : " " + s;
    last = s;
  }
  return text;
}
