// Boards as SVG, either pasted that way or made by board.js. They are much smaller than PNGs and are stored as they are.
export const SVG_TYPE = "image/svg+xml";

const PNG_TYPE = "image/png";
const MAX_SIZE = 20000;         // Characters. Past this, a PNG is likely smaller.
const DRAWN_WIDTH = 720;

// Returns { bytes, width, height }, or null if it should be pasted as a PNG instead
export function readSvg(text) {
  const svg = new DOMParser().parseFromString(text, SVG_TYPE).documentElement;
  if (svg.localName !== "svg" || svg.querySelector("parsererror")) { return null; }

  const viewBox = (svg.getAttribute("viewBox") ?? "").trim().split(/[\s,]+/);
  const width = pixels(svg.getAttribute("width")) || pixels(viewBox[2]);
  const height = pixels(svg.getAttribute("height")) || pixels(viewBox[3]);
  if (!width || !height) { return null; }

  // Some browsers won't draw an SVG without these
  svg.setAttribute("width", width);
  svg.setAttribute("height", height);
  const clean = new XMLSerializer().serializeToString(svg);
  return clean.length <= MAX_SIZE && clean.startsWith("<svg") ? { bytes: new TextEncoder().encode(clean), width, height } : null;
}

// Tells stored images apart by how they start. Returns null if it's neither type.
export function imageType(bytes) {
  if (bytes?.[0] === 0x89 && bytes[1] === 0x50) { return PNG_TYPE; }
  return bytes && new TextDecoder().decode(bytes.subarray(0, 4)) === "<svg" ? SVG_TYPE : null;
}

export async function decodeImage(bytes) {
  const type = imageType(bytes);
  const blob = new Blob([bytes], { type });
  return type === SVG_TYPE ? drawSvg(blob) : createImageBitmap(blob);
}

// createImageBitmap can't read an SVG directly
async function drawSvg(blob) {
  const url = URL.createObjectURL(blob);
  try {
    const image = new Image();
    await new Promise((resolve, reject) => {
      image.onload = resolve;
      image.onerror = () => reject(new Error("the SVG is damaged"));
      image.src = url;
    });
    const canvas = document.createElement("canvas");
    canvas.width = DRAWN_WIDTH;
    canvas.height = Math.max(1, Math.round(DRAWN_WIDTH * image.height / image.width));
    canvas.getContext("2d").drawImage(image, 0, 0, canvas.width, canvas.height);
    return await createImageBitmap(canvas);
  } finally {
    URL.revokeObjectURL(url);
  }
}

function pixels(length) {
  return /^\d*\.?\d+(px)?$/.test(length ?? "") ? parseFloat(length) : 0;
}
