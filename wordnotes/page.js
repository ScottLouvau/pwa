// The page's SVG format: writing it, reading it back, and the template behind every page.
import { PAGE_WIDTH, PAGE_HEIGHT, LINE_WIDTH } from "./ink.js";

export const OUTSIDE_COLOR = "#3a3a3c";

const GRID = 36;
const DARK_COLUMNS = [72, 252, 288, 468, 504, 684];
const DARK_ROWS = [36, 612];
const TEMPLATE_LINE_WIDTH = 2;

// Slightly see-through, so crossings are darker. Rows and columns must be separate paths for that to work.
export const TEMPLATE_PATHS = [
  { color: "#8befff", opacity: 0.517, d: columns(gridLines(PAGE_WIDTH, DARK_COLUMNS)) },
  { color: "#8befff", opacity: 0.517, d: rows(gridLines(PAGE_HEIGHT, DARK_ROWS)) },
  { color: "#238a9d", opacity: 0.65, d: columns(DARK_COLUMNS) },
  { color: "#238a9d", opacity: 0.65, d: rows(DARK_ROWS) },
];

let templatePaths = null;

export function drawTemplate(context) {
  templatePaths ??= TEMPLATE_PATHS.map(({ d }) => new Path2D(d));
  context.fillStyle = "#fff";
  context.fillRect(0, 0, PAGE_WIDTH, PAGE_HEIGHT);
  context.lineWidth = TEMPLATE_LINE_WIDTH;
  context.lineCap = "butt";
  TEMPLATE_PATHS.forEach(({ color, opacity }, i) => {
    context.globalAlpha = opacity;
    context.strokeStyle = color;
    context.stroke(templatePaths[i]);
  });
  context.globalAlpha = 1;
}

// Separate a page's items into images and lines, as pageToSvg and pageToBinary need them.
// 'after' is how many lines were drawn before an image was added.
export function splitItems(items) {
  const images = [], lines = [];
  for (const item of items) {
    if (item.d) { lines.push(item); } else { images.push({ ...item, after: lines.length }); }
  }
  return { images, lines };
}

// The reverse of splitItems
export function joinItems({ images, lines }) {
  const items = [...lines];
  // Last first, so earlier spots don't shift
  for (const { after, ...image } of images.toReversed()) { items.splice(after, 0, image); }
  return items;
}

// images: [{ href, x, y, width, height, after }]
// lines:  [{ d, t }, ...] in the order drawn. Pauses (t) are written as one list to save space, with - if unknown.
export function pageToSvg(images, lines) {
  const pauses = lines.map(({ t }) => t ?? "-").join(" ");
  return [
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${PAGE_WIDTH} ${PAGE_HEIGHT}" style="background:${OUTSIDE_COLOR}">`,
    // Far larger than the page, to color the space around it in viewers that ignore the style above
    `<path fill="${OUTSIDE_COLOR}" d="M-9999-9999h20000v20000h-20000z"/>`,
    `<path fill="#fff" d="M0 0h${PAGE_WIDTH}v${PAGE_HEIGHT}H0z"/>`,
    ...TEMPLATE_PATHS.map(({ color, opacity, d }) =>
      `<path stroke="${color}" stroke-opacity="${opacity}" stroke-width="${TEMPLATE_LINE_WIDTH}" fill="none" d="${d}"/>`),
    ...images.map((i) => `<image href="${i.href}" x="${i.x}" y="${i.y}" width="${i.width}" height="${i.height}" data-after="${i.after}"/>`),
    `<g fill="none" stroke="#000" stroke-width="${LINE_WIDTH}" stroke-linecap="round" stroke-linejoin="round"${/\d/.test(pauses) ? ` data-pauses="${pauses}"` : ""}>`,
    ...lines.map(({ d }) => `<path d="${d}"/>`),
    `</g>`,
    `</svg>`,
  ].join("\n");
}

// The reverse of pageToSvg. Also reads exports from before v8, which had no pauses or image order,
// and from v2, which had the template as an image.
export function svgToPage(text) {
  const svg = new DOMParser().parseFromString(text, "image/svg+xml").documentElement;
  const writing = svg.localName === "svg"
    && svg.getAttribute("viewBox") === `0 0 ${PAGE_WIDTH} ${PAGE_HEIGHT}`
    && svg.querySelector("g[stroke-linecap=round]");
  if (!writing) { throw new Error("it isn't a page exported from Wordnotes"); }

  const paths = [...svg.querySelectorAll("g > path")].map((path) => path.getAttribute("d"));
  if (!paths.every((d) => /^M[-\d. ]+(c[-\d. ]+|h\.1)$/.test(d))) { throw new Error("some of its writing is damaged"); }

  // If lines were added or removed by hand, there's no telling which pause is whose
  const pauses = writing.getAttribute("data-pauses")?.split(" ") ?? [];
  const toPause = (text) => pauses.length === paths.length && /^\d+$/.test(text) && text <= 255 ? Number(text) : undefined;
  const lines = paths.map((d, i) => ({ d, t: toPause(pauses[i]) }));

  const images = [];
  for (const image of svg.querySelectorAll("image")) {
    const [x, y, width, height] = ["x", "y", "width", "height"].map((name) => Number(image.getAttribute(name)));
    if (width === PAGE_WIDTH && height === PAGE_HEIGHT) { continue; }    // The v2 template
    if (![x, y].every(Number.isFinite) || !(width > 0) || !(height > 0)) { throw new Error("an image in it is damaged"); }
    const after = Math.min(lines.length, parseInt(image.getAttribute("data-after")) || 0);
    images.push({ href: image.getAttribute("href") ?? "", x, y, width, height, after });
  }
  return { images, lines };
}

function gridLines(size, except) {
  const lines = [];
  for (let at = GRID; at < size; at += GRID) {
    if (!except.includes(at)) { lines.push(at); }
  }
  return lines;
}

function columns(positions) {
  return positions.map((x, i) => i ? `m${x - positions[i - 1]}-${PAGE_HEIGHT}v${PAGE_HEIGHT}` : `M${x} 0v${PAGE_HEIGHT}`).join("");
}

function rows(positions) {
  return positions.map((y, i) => i ? `m-${PAGE_WIDTH} ${y - positions[i - 1]}h${PAGE_WIDTH}` : `M0 ${y}h${PAGE_WIDTH}`).join("");
}
