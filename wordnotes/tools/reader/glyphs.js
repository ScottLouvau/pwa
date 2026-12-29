// Compares handwriting to labeled samples of the same person's writing. There's no image and no model:
// a character's lines become 32 evenly spaced points, and the closest sample's points win.
import { pathToPoints, boundsOf } from "../../ink.js";

const POINTS = 32;
const COUNT_PENALTY = 0.08;     // For a sample drawn with one more or one fewer line
const CLOSED = 0.35;            // Ends this close (as a part of its size) make a loop, like an O

// path: 'M...' as saved by WordNotes. index: its place in the order drawn.
export function newStroke(path, index) {
  const points = pathToPoints(path);
  const lengths = [0];
  for (let i = 1; i < points.length; i++) {
    lengths.push(lengths[i - 1] + Math.hypot(points[i][0] - points[i - 1][0], points[i][1] - points[i - 1][1]));
  }
  return { index, points, lengths, length: Math.max(0.1, lengths[lengths.length - 1]), box: withSize(boundsOf(points)) };
}

export function joinBoxes(boxes) {
  return withSize({
    left: Math.min(...boxes.map((b) => b.left)), top: Math.min(...boxes.map((b) => b.top)),
    right: Math.max(...boxes.map((b) => b.right)), bottom: Math.max(...boxes.map((b) => b.bottom)),
  });
}

function withSize({ left, top, right, bottom }) {
  return { left, top, right, bottom, width: right - left, height: bottom - top, x: (left + right) / 2, y: (top + bottom) / 2 };
}

// { count, points }, with points as [x, y, x, y, ...], centered and scaled to fit a unit square
export function shapeOf(strokes) {
  const total = strokes.reduce((sum, stroke) => sum + stroke.length, 0);
  const counts = strokes.map((stroke) => Math.max(2, Math.round(stroke.length / total * POINTS)));
  for (let extra = counts.reduce((a, b) => a + b) - POINTS; extra; extra -= Math.sign(extra)) {
    counts[counts.indexOf(Math.max(...counts))] -= Math.sign(extra);
  }

  const spaced = strokes.flatMap((stroke, i) => spaceEvenly(stroke, counts[i]));
  const box = withSize(boundsOf(spaced));
  const size = Math.max(box.width, box.height, 1);
  return { count: strokes.length, points: Float32Array.from(spaced.flatMap(([x, y]) => [(x - box.x) / size, (y - box.y) / size])) };
}

// Distance to the closest sample of each label: { label: distance }, leaving out any that are far off
export function matchGlyph(strokes, samples) {
  const shape = shapeOf(strokes);
  const ways = waysToDraw(shape);
  const found = {};
  for (const sample of samples) {
    const penalty = COUNT_PENALTY * Math.abs(sample.count - shape.count);
    if (penalty > COUNT_PENALTY) { continue; }
    for (const points of ways) {
      const limit = found[sample.label] ?? 1;
      const difference = penalty + compare(points, sample.points, limit - penalty);
      if (difference < limit) { found[sample.label] = difference; }
    }
  }
  return found;
}

export function closest(match, isAllowed = () => true) {
  let label = "", distance = 1;
  for (const key in match) {
    if (match[key] < distance && isAllowed(key)) { distance = match[key]; label = key; }
  }
  return { label, distance };
}

function spaceEvenly({ points, lengths }, count) {
  if (points.length < 2) { return new Array(count).fill(points[0]); }
  const spaced = [];
  let next = 1;
  for (let i = 0; i < count; i++) {
    const at = lengths[lengths.length - 1] * i / (count - 1);
    while (next < lengths.length - 1 && lengths[next] < at) { next++; }
    const [ax, ay] = points[next - 1], [bx, by] = points[next];
    const gap = lengths[next] - lengths[next - 1];
    const part = gap ? (at - lengths[next - 1]) / gap : 0;
    spaced.push([ax + (bx - ax) * part, ay + (by - ay) * part]);
  }
  return spaced;
}

// A single line can be drawn from either end, and a loop from anywhere
function waysToDraw({ count, points }) {
  if (count > 1) { return [points]; }
  const end = 2 * POINTS - 2;
  const isLoop = Math.hypot(points[0] - points[end], points[1] - points[end + 1]) < CLOSED;
  const ways = [];
  for (let start = 0; start < (isLoop ? POINTS : 1); start += 2) {
    const forward = new Float32Array(2 * POINTS), backward = new Float32Array(2 * POINTS);
    for (let i = 0; i < POINTS; i++) {
      const from = (i + start) % POINTS;
      forward.set(points.subarray(2 * from, 2 * from + 2), 2 * i);
      backward.set(points.subarray(2 * from, 2 * from + 2), 2 * (POINTS - 1 - i));
    }
    ways.push(forward, backward);
  }
  return ways;
}

function compare(a, b, limit) {
  let sum = 0;
  for (let i = 0; i < 2 * POINTS; i += 2) {
    sum += Math.hypot(a[i] - b[i], a[i + 1] - b[i + 1]);
    if (sum > limit * POINTS) { return Infinity; }
  }
  return sum / POINTS;
}
