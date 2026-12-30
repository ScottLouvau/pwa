// Turns raw pen samples into a few cubic Bezier segments, and those into a compact SVG path.
// All coordinates are template units: the page is 756 x 1188.

export const PAGE_WIDTH = 756;
export const PAGE_HEIGHT = 1188;
export const LINE_WIDTH = 1.8;

const FIT_TOLERANCE = 0.35;   // Farthest a fitted curve may be from the samples
const MIN_SPACING = 0.15;     // Drop samples closer together than this
const TIDY_SPACING = 0.3;     // Look for hooks and loops with points this close together
const TANGENT_SPAN = 0.8;     // Measure line direction over at least this distance
const MAX_HOOK = 4;           // Trim at most this much from each end of a line,
const MAX_HOOK_PART = 0.4;    // and at most this part of its length
const HOOK_TURN = 0.5;        // A hook turns by more than 60 degrees (this is the cosine)
const HOOK_REACH = 0.9;       // and stays this close to the rest of the line, so it's mostly hidden by it.
const MAX_BACK_REACH = 1.6;   // One that doubles back (turns by more than 120 degrees) may reach this far,
const BACK_REACH_PART = 0.08; // but only this part of the line's length, to keep the short side of a checkmark

const STUB_SEARCH = 6;        // Look this far from each end for a sharp turn, with only a stub after it
const STUB_TURN = 60;         // Degrees
const FOLD_TURN = 105;        // A stub that turns more than this folds back,
const MAX_FOLD = 2.6;         // and may be this long,
const FOLD_PART = 0.22;       // and this part of the line's length if it stays within FOLD_REACH of the rest.
const FOLD_REACH = 1.5;       // That keeps the short side of a checkmark and the tail of a small 'a'.
const MAX_STUB = 1.3;         // One that sticks out square may only be this long, to keep the edges of a bracket,
const MAX_HIDDEN_STUB = 2;    // or this long if it stays within STUB_REACH
const STUB_REACH = 1.2;
const STUB_PART = 0.1;

const MIN_LOOP = 9;           // Only close loops with at least this much line,
const MIN_LOOP_TURN = 250;    // that turn between this many degrees
const MAX_LOOP_TURN = 520;    // and this many,
const MIN_LOOP_AREA = 0.045;  // and enclose this part of their length squared. A circle is 0.08.
const MAX_LOOP_GAP = 2.4;     // The ends must come this close,
const LOOP_GAP_PART = 0.15;   // and within this part of the length,
const MAX_LOOP_TAIL = 4.5;    // after cutting at most this much from each,
const LOOP_TAIL_PART = 0.13;  // and at most this part of the length
const LOOP_TAIL_COST = 0.12;  // Cutting 1 more has to bring the ends at least this much closer
const LOOP_TAIL_REACH = 2.2;  // What's cut must stay this close to the loop,
const LOOP_REACH_PART = 0.05; // and within this part of the length, so 6, 9, and e keep their tails
const LOOP_JOIN_SPAN = 5;     // Bend this much of each end to make them meet

const PRECISION = 10;         // Path coordinates are rounded to 1/PRECISION

const sub = (a, b) => [a[0] - b[0], a[1] - b[1]];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1];
const along = (p, dir, length) => [p[0] + dir[0] * length, p[1] + dir[1] * length];
const distance = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);

// Convert samples [[x, y], ...] to an SVG path 'd' string.
export function strokeToPath(samples) {
  const points = clean(samples);
  return points.length < 2 ? dotPath(samples[0]) : fitPath(points);
}

// A path from strokeToPath without hooks and stubs at its ends, and with its loop closed if it nearly is.
// This is only for drawing it: what's saved is the line as it was written.
export function tidyPath(path) {
  const points = spaceOut(pathToPoints(path));
  if (points.length < 4) { return path; }
  let tidy = trimHook(trimHook(points).reverse()).reverse();
  if (tidy.length >= 4) { tidy = closeLoop(trimStub(trimStub(tidy).reverse()).reverse()); }

  const isSame = tidy.length === points.length && tidy.every((p, i) => distance(p, points[i]) === 0);
  return isSame || tidy.length < 2 ? path : fitPath(tidy);
}

function fitPath(points) {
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

// Remove near-duplicate samples, then lightly average neighbors to hide sensor jitter.
function clean(samples) {
  const kept = [samples[0]];
  for (const p of samples) {
    if (distance(p, kept[kept.length - 1]) >= MIN_SPACING) { kept.push(p); }
  }

  return kept.map((p, i) => {
    if (i === 0 || i === kept.length - 1) { return p; }
    const a = kept[i - 1], b = kept[i + 1];
    return [(a[0] + 2 * p[0] + b[0]) / 4, (a[1] + 2 * p[1] + b[1]) / 4];
  });
}

// Add points along a line until they're close enough together to find the turns in it
function spaceOut(points) {
  const spaced = [points[0]];
  for (let i = 1; i < points.length; i++) {
    const from = points[i - 1], move = sub(points[i], from);
    const steps = Math.ceil(Math.hypot(...move) / TIDY_SPACING);
    for (let step = 1; step <= steps; step++) { spaced.push(along(from, move, step / steps)); }
  }
  return spaced;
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

  // Cut at the farthest turn that leaves only a hook after it, because a hook can have several turns.
  // Every point around a turn sees it, so use the sharpest of them. The first one is short of the line's real end.
  let end = last, length = 0, sharpest = HOOK_TURN;
  for (let i = last - 1; i > 0; i--) {
    length += distance(points[i], points[i + 1]);
    if (length > allowed) { break; }
    const straightness = -dot(direction(points, i, 0), direction(points, i, last));
    if (straightness >= HOOK_TURN) { sharpest = HOOK_TURN; }
    if (straightness >= sharpest) { continue; }
    const reach = straightness < -HOOK_TURN ? backReach : HOOK_REACH;
    // Only the line leading to it counts. In a 0, the end is also close to the start, but it isn't a hook.
    let near = i;
    for (let span = 0; near > 0 && span < 2 * MAX_HOOK; near--) { span += distance(points[near], points[near - 1]); }
    const rest = points.slice(near, i + 1);
    if (points.slice(i + 1).every((p) => distanceToPoints(p, rest) <= reach)) { end = i; sharpest = straightness; }
  }
  return points.slice(0, end + 1);
}

// Remove a short stub after a sharp turn at the start of a line, which trimHook leaves when it sticks out.
// Turns in a letter, like the one before the bar of a G, are farther from the end.
function trimStub(points) {
  const lengths = lengthsAlong(points);
  const total = lengths[lengths.length - 1];
  const turn = findEndTurn(points, lengths);
  if (!turn) { return points; }

  const rest = points.filter((_, i) => lengths[i] > turn.at);
  const reach = rest.length > 1 ? distanceToPoints(points[0], rest) : 0;
  let allowed;
  if (turn.degrees > FOLD_TURN) {
    allowed = Math.min(MAX_FOLD, total * (reach <= FOLD_REACH ? FOLD_PART : STUB_PART));
  } else {
    allowed = Math.min(reach < STUB_REACH ? MAX_HIDDEN_STUB : MAX_STUB, total * STUB_PART);
  }
  return turn.at <= allowed ? [pointAlong(points, lengths, turn.at), ...rest] : points;
}

// The sharpest turn near the start of a line: { at, degrees }, where at is how far along it is
function findEndTurn(points, lengths) {
  const total = lengths[lengths.length - 1];
  let best = null;
  if (total < STUB_SEARCH) { return best; }
  for (let at = 0.4; at <= STUB_SEARCH && at < total - 1.5; at += 0.2) {
    const corner = pointAlong(points, lengths, at);
    const before = sub(corner, pointAlong(points, lengths, Math.max(0, at - 1)));
    const after = sub(pointAlong(points, lengths, at + 1.2), corner);
    const degrees = angleBetween(before, after);
    if (degrees > STUB_TURN && (!best || degrees > best.degrees + 10)) {
      best = { at, degrees };
    } else if (best && at > best.at + 1.2) {
      break;
    }
  }
  return best;
}

// If a line goes around once and its ends nearly meet, like an O, cut off any overlap and join them.
function closeLoop(points) {
  const lengths = lengthsAlong(points);
  const total = lengths[lengths.length - 1];
  if (total < MIN_LOOP) { return points; }
  const turned = degreesTurned(points);
  if (turned < MIN_LOOP_TURN || turned > MAX_LOOP_TURN) { return points; }

  // Find where the ends come closest, without cutting off more than it's worth
  const allowed = Math.min(MAX_LOOP_TAIL, total * LOOP_TAIL_PART);
  const maxGap = Math.min(MAX_LOOP_GAP, total * LOOP_GAP_PART);
  let best = null;
  for (let i = 0; lengths[i] <= allowed; i++) {
    for (let j = points.length - 1; j > i && total - lengths[j] <= allowed; j--) {
      const gap = distance(points[i], points[j]);
      const cost = gap + LOOP_TAIL_COST * (lengths[i] + total - lengths[j]);
      if (gap <= maxGap && (!best || cost < best.cost)) { best = { cost, i, j }; }
    }
  }
  if (!best) { return points; }

  const loop = points.slice(best.i, best.j + 1);
  const tails = [...points.slice(0, best.i), ...points.slice(best.j + 1)];
  const reach = Math.min(LOOP_TAIL_REACH, total * LOOP_REACH_PART);
  if (loop.length < 5 || !isRound(loop) || tails.some((p) => distanceToPoints(p, loop) > reach)) { return points; }

  const [first, last] = [loop[0], loop[loop.length - 1]];
  const middle = [(first[0] + last[0]) / 2, (first[1] + last[1]) / 2];
  return moveStart(moveStart(loop, middle).reverse(), middle).reverse();
}

// Whether a loop encloses enough, and its ends carry on into each other, unlike an A or R
function isRound(loop) {
  const lengths = lengthsAlong(loop);
  const total = lengths[lengths.length - 1];
  let area = 0;
  let [ax, ay] = loop[loop.length - 1];
  for (const [bx, by] of loop) { area += (ax * by - bx * ay) / 2; ax = bx; ay = by; }
  if (Math.abs(area) < MIN_LOOP_AREA * total * total) { return false; }

  const span = Math.min(3, total * 0.15);
  const leaving = sub(pointAlong(loop, lengths, span), loop[0]);
  const arriving = sub(loop[loop.length - 1], pointAlong(loop, lengths, total - span));
  return angleBetween(leaving, arriving) < 130;
}

// Move the start of a line, and bend what's after it to follow smoothly
function moveStart(points, to) {
  const lengths = lengthsAlong(points);
  const span = Math.min(LOOP_JOIN_SPAN, lengths[lengths.length - 1] / 4);
  const move = sub(to, points[0]);
  return points.map((p, i) => {
    const t = Math.min(1, lengths[i] / span);
    return along(p, move, (1 - t) ** 2 * (1 + 2 * t));
  });
}

// How far around a line goes in total, with left and right turns canceling out
function degreesTurned(points) {
  let total = 0, from = points[0], before = null;
  for (const p of points) {
    if (distance(p, from) < TANGENT_SPAN) { continue; }
    const step = sub(p, from), angle = Math.atan2(step[1], step[0]);
    if (before !== null) {
      const turn = angle - before;
      total += turn - 2 * Math.PI * Math.round(turn / (2 * Math.PI));
    }
    before = angle;
    from = p;
  }
  return Math.abs(total) * 180 / Math.PI;
}

function angleBetween(a, b) {
  const cosine = dot(a, b) / (Math.hypot(...a) * Math.hypot(...b) || 1);
  return Math.acos(Math.min(1, Math.max(-1, cosine))) * 180 / Math.PI;
}

// How far along a line each of its points is
function lengthsAlong(points) {
  const lengths = [0];
  for (let i = 1; i < points.length; i++) { lengths.push(lengths[i - 1] + distance(points[i], points[i - 1])); }
  return lengths;
}

function pointAlong(points, lengths, at) {
  const i = lengths.findIndex((length, index) => index > 0 && length >= at);
  if (i < 0) { return points[points.length - 1]; }
  const gap = lengths[i] - lengths[i - 1];
  return along(points[i - 1], sub(points[i], points[i - 1]), gap ? (at - lengths[i - 1]) / gap : 0);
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
