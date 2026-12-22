import { MAP } from "./basemap";

/** Outlines in a box from -10 to 10. Every shape is told apart without its colour. */
const SHAPES: Record<string, (c: Path2D) => void> = {
  circle: (p) => p.arc(0, 0, 6, 0, 7),
  square: (p) => p.rect(-5.5, -5.5, 11, 11),
  diamond: (p) => polygon(p, [0, -8, 7, 0, 0, 8, -7, 0]),
  triangle: (p) => polygon(p, [0, -7.5, 7.5, 6, -7.5, 6]),
  // A gauge: a post with a level mark.
  bar: (p) => polygon(p, [-2.5, -8, 2.5, -8, 2.5, -1.5, 7, -1.5, 7, 2.5, 2.5, 2.5, 2.5, 8, -2.5, 8]),
  plane: (p) =>
    polygon(
      p,
      [
        0, -9, 1.7, -6, 1.7, -2, 9, 3, 9, 5, 1.7, 2.6, 1.2, 6.5, 3.6, 8.3, 3.6, 9.5, 0, 8.6, -3.6, 9.5, -3.6, 8.3, -1.2, 6.5,
        -1.7, 2.6, -9, 5, -9, 3, -1.7, -2, -1.7, -6,
      ],
    ),
  camera: (p) => {
    polygon(p, [-8, -5, 3.5, -5, 3.5, 5, -8, 5]);
    polygon(p, [4.5, -1.5, 8.5, -4.5, 8.5, 4.5, 4.5, 1.5]);
  },
  drop: (p) => polygon(p, [0, -8.5, 3, -4, 5.2, 0, 5.4, 3, 3.8, 6, 0, 7.5, -3.8, 6, -5.4, 3, -5.2, 0, -3, -4]),
  flame: (p) => polygon(p, [0.5, -9, 2.2, -4.5, 4, -6, 5.8, -1, 5.5, 3.5, 3.2, 7, -3.2, 7, -5.6, 3.5, -5.2, -1, -2.8, -3.6]),
  // A mast with a cone that shows the wind.
  wind: (p) => polygon(p, [-6, -8, 7, -5, 7, -0.5, -4, 1.5, -4, 8.5, -6, 8.5]),
  arrow: (p) => polygon(p, [0, -9, 4.5, -2.5, 1, -3.8, 1, 9, -1, 9, -1, -3.8, -4.5, -2.5]),
};

function polygon(p: Path2D, points: number[]) {
  p.moveTo(points[0] as number, points[1] as number);
  for (let i = 2; i < points.length; i += 2) p.lineTo(points[i] as number, points[i + 1] as number);
  p.closePath();
}

const RATIO = 2;
const SIZE = 24;

/** The name of a mark as the map asks for it: `mark|shape|#colour`. */
export const markName = (shape: string, colour: string) => `mark|${shape}|${colour}`;

export function drawMark(name: string): { data: ImageData; pixelRatio: number } | undefined {
  const [kind, shape = "", colour = "#fff"] = name.split("|");
  if (kind !== "mark") return undefined;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = SIZE * RATIO;
  const c = canvas.getContext("2d");
  if (!c) return undefined;
  c.scale(RATIO, RATIO);
  c.translate(SIZE / 2, SIZE / 2);
  const path = new Path2D();
  (SHAPES[shape] ?? (SHAPES.circle as (p: Path2D) => void))(path);
  c.lineJoin = "round";
  if (shape !== "arrow") {
    c.strokeStyle = MAP.halo;
    c.lineWidth = 3;
    c.stroke(path);
  }
  c.fillStyle = colour;
  c.fill(path);
  return { data: c.getImageData(0, 0, canvas.width, canvas.height), pixelRatio: RATIO };
}

/** The same shape for legends and lists. */
export function markPath(shape: string): string {
  const parts: string[] = [];
  const record = {
    arc: () => parts.push("M6 0A6 6 0 1 1-6 0A6 6 0 1 1 6 0Z"),
    rect: (x: number, y: number, w: number, h: number) => parts.push(`M${x} ${y}h${w}v${h}h${-w}Z`),
    moveTo: (x: number, y: number) => parts.push(`M${x} ${y}`),
    lineTo: (x: number, y: number) => parts.push(`L${x} ${y}`),
    closePath: () => parts.push("Z"),
  };
  (SHAPES[shape] ?? (SHAPES.circle as (p: Path2D) => void))(record as unknown as Path2D);
  return parts.join("");
}
