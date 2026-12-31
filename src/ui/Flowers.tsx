import type { CSSProperties } from "react";

interface Flower {
  x: number;
  y: number;
  radius: number;
}

interface Props {
  burst: boolean;
}

/** How long the seeds take to fly away, from the first flower to the last. */
export const BURST_MS = 1800;
const FLOWER_DELAY_MS = 120;

// Where the stems end in installer-background.svg.
const FLOWERS: Flower[] = [
  { x: 126.4, y: 189.4, radius: 46 },
  { x: 183.5, y: 476.8, radius: 34 },
  { x: 755, y: 190.1, radius: 56 },
  { x: 724.7, y: 512.5, radius: 32 },
];

const SEEDS = FLOWERS.flatMap((flower, index) => [
  ...ring(flower, index, 24, 0.74, 0),
  ...ring(flower, index, 12, 0.42, 15),
]);

function ring(
  { x, y, radius }: Flower,
  index: number,
  count: number,
  reach: number,
  offset: number,
) {
  const length = radius * reach;
  const delay = index * FLOWER_DELAY_MS;
  return Array.from({ length: count }, (_, seed) => {
    const angle = offset + (seed * 360) / count;
    const direction = ((angle + between(-12, 12)) * Math.PI) / 180;
    const distance = between(120, 420);
    const flownX = x + Math.cos(direction) * distance;
    const flownY = y + Math.sin(direction) * distance;
    return {
      path: seedPath(length),
      style: {
        transform: `translate(${x}px, ${y}px) rotate(${angle}deg)`,
        "--flown": `translate(${flownX}px, ${flownY}px) rotate(${angle + between(-90, 90)}deg) scale(1.3)`,
        animationDelay: `${delay}ms`,
        animationDuration: `${BURST_MS - delay}ms`,
      } as CSSProperties,
    };
  });
}

function between(min: number, max: number) {
  return min + Math.random() * (max - min);
}

/** A seed that points to the right, with its tuft at the end. */
function seedPath(length: number) {
  const tuft = [-0.95, -0.5, 0, 0.5, 0.95].map((angle) => {
    const x = length * (1 + 0.36 * Math.cos(angle));
    const y = length * 0.36 * Math.sin(angle);
    return `M${length},0L${x},${y}`;
  });
  return `M0,0L${length},0${tuft.join("")}`;
}

/** The dandelion heads of the installer's background, placed on it like `bg-cover bg-top`. */
function Flowers({ burst }: Props) {
  return (
    <svg
      className="absolute inset-0 -z-10 size-full"
      viewBox="0 0 900 640"
      preserveAspectRatio="xMidYMin slice"
      aria-hidden
    >
      <g fill="none" stroke="#f6e6bd" strokeWidth={1.5} strokeLinecap="round">
        {SEEDS.map(({ path, style }, index) => (
          <path
            key={index}
            className={burst ? "animate-seed-burst" : undefined}
            style={style}
            d={path}
          />
        ))}
      </g>
      {FLOWERS.map(({ x, y, radius }) => (
        <circle key={x} cx={x} cy={y} r={radius * 0.17} fill="#0a2427" />
      ))}
    </svg>
  );
}

export default Flowers;
