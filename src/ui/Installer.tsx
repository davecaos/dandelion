import type { AnimationItem } from "lottie-web";
import lottie from "lottie-web/build/player/lottie_light";
import type { PointerEvent } from "react";
import { useEffect, useRef, useState } from "react";
import animationData from "../assets/dandelion-loading.json";
import arrow from "../assets/installer-arrow.svg";
import background from "../assets/installer-background.svg";
import Flowers, { BURST_MS } from "./Flowers";

interface Props {
  /** Whether there is already a Dandelion in Applications. */
  replaces: boolean;
  loadFolderIcon: () => Promise<ArrayBuffer>;
  onInstall: () => Promise<void>;
  onOpenInstalled: () => Promise<void>;
}

interface Point {
  x: number;
  y: number;
}

// Before the first frame the seeds are still growing, and after the last one none is left.
const FULL_FRAME = 16;
const BARE_FRAME = 176;

const HOME: Point = { x: 0, y: 0 };
/** Where the folder is, in pixels from the place of the icon. */
const FOLDER: Point = { x: 400, y: 0 };
/** Enough for the icon to touch the folder or its name. */
const DROP_RADIUS = 135;
const GLIDE_MS = 250;

function frameAt({ x }: Point) {
  const progress = Math.min(Math.max(x / FOLDER.x, 0), 1);
  return FULL_FRAME + progress * (BARE_FRAME - FULL_FRAME);
}

function isOverFolder({ x, y }: Point) {
  return Math.hypot(x - FOLDER.x, y - FOLDER.y) < DROP_RADIUS;
}

/** How far the pointer is from where it took the icon. */
function offset(event: PointerEvent, grabbed: Point): Point {
  return { x: event.clientX - grabbed.x, y: event.clientY - grabbed.y };
}

function Installer({
  replaces,
  loadFolderIcon,
  onInstall,
  onOpenInstalled,
}: Props) {
  const flower = useRef<HTMLSpanElement>(null);
  const animation = useRef<AnimationItem>(null);
  const [position, setPosition] = useState(HOME);
  /** Where the pointer was when it took the icon. `null` when nobody is dragging. */
  const [grabbed, setGrabbed] = useState<Point | null>(null);
  const [busy, setBusy] = useState(false);
  const [burst, setBurst] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [folderIcon, setFolderIcon] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    let objectUrl: string | null = null;
    loadFolderIcon()
      .then((png) => {
        if (!active) {
          return;
        }
        objectUrl = URL.createObjectURL(new Blob([png]));
        setFolderIcon(objectUrl);
      })
      .catch((cause) => {
        if (active) {
          setError(String(cause));
        }
      });
    return () => {
      active = false;
      if (objectUrl !== null) {
        URL.revokeObjectURL(objectUrl);
      }
    };
  }, [loadFolderIcon]);

  useEffect(() => {
    animation.current = lottie.loadAnimation({
      container: flower.current!,
      renderer: "svg",
      autoplay: false,
      animationData,
      rendererSettings: { viewBoxSize: "135 75 450 450" },
    });
    return () => animation.current?.destroy();
  }, []);

  useEffect(() => {
    animation.current?.goToAndStop(frameAt(position), true);
  }, [position]);

  function glide(from: Point, to: Point) {
    const start = performance.now();
    return new Promise<void>((resolve) => {
      function step() {
        const progress = Math.min((performance.now() - start) / GLIDE_MS, 1);
        setPosition({
          x: from.x + (to.x - from.x) * progress,
          y: from.y + (to.y - from.y) * progress,
        });
        if (progress < 1) {
          requestAnimationFrame(step);
        } else {
          resolve();
        }
      }
      requestAnimationFrame(step);
    });
  }

  async function goHome(from: Point) {
    setGrabbed(null);
    setBusy(true);
    await glide(from, HOME);
    setBusy(false);
  }

  async function install(from: Point) {
    setGrabbed(null);
    setBusy(true);
    setError(null);
    setBurst(true);
    const flown = new Promise((resolve) => setTimeout(resolve, BURST_MS));
    // Not awaited, because it does not advance while the window is hidden.
    glide(from, FOLDER);
    try {
      await onInstall();
      await flown;
      await onOpenInstalled();
    } catch (cause) {
      setError(String(cause));
      await flown;
      setBurst(false);
      goHome(FOLDER);
    }
  }

  function grab(event: PointerEvent) {
    // WebKit also sends these events to a disabled button.
    if (!busy && event.button === 0 && !event.ctrlKey) {
      event.currentTarget.setPointerCapture(event.pointerId);
      setGrabbed({ x: event.clientX, y: event.clientY });
    }
  }

  function drag(event: PointerEvent) {
    if (grabbed !== null) {
      setPosition(offset(event, grabbed));
    }
  }

  function drop(event: PointerEvent) {
    if (grabbed !== null) {
      // `position` can lack the last move.
      const dropped = offset(event, grabbed);
      if (isOverFolder(dropped)) {
        install(dropped);
      } else {
        goHome(dropped);
      }
    }
  }

  return (
    <main
      className="fixed inset-0 flex flex-col items-center justify-center gap-12 overflow-hidden bg-[#134045] bg-cover bg-top text-white select-none"
      style={{ backgroundImage: `url("${background}")` }}
    >
      <Flowers burst={burst} />
      <h1 className="text-2xl font-semibold">Drag Dandelion to Applications</h1>
      <div className="relative flex w-136 justify-between">
        <img
          className="absolute top-[43px] left-[138px]"
          src={arrow}
          alt=""
          width={240}
          height={80}
          draggable={false}
        />
        <div className="relative z-10 w-[122px] text-center">
          <div className="flex h-[166px] items-center">
            <button
              type="button"
              className="block size-[122px] cursor-grab touch-none rounded-[27px] border-0 bg-transparent bg-linear-to-b/srgb from-dusk to-dawn p-0 shadow-lg focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-white active:cursor-grabbing disabled:opacity-100"
              style={{ translate: `${position.x}px ${position.y}px` }}
              disabled={busy}
              onPointerDown={grab}
              onPointerMove={drag}
              onPointerUp={drop}
              onPointerCancel={() => grabbed !== null && goHome(position)}
              // A click with no pointer comes from the keyboard.
              onClick={(event) => event.detail === 0 && install(HOME)}
              aria-label="Install Dandelion"
            >
              {/* The seeds fly out of the icon, but the stem ends at its lower edge. */}
              <span
                className="block size-[122px] [clip-path:inset(-100vh_-100vw_0)] [&_svg]:overflow-visible"
                ref={flower}
              />
            </button>
          </div>
          <p className="mt-3">Dandelion</p>
        </div>
        <div className="w-[166px] text-center">
          <div className="flex h-[166px] items-center justify-center">
            {folderIcon !== null && (
              <img
                className={
                  isOverFolder(position)
                    ? "scale-110 brightness-110 transition"
                    : "transition"
                }
                src={folderIcon}
                alt=""
                width={147}
                height={147}
                draggable={false}
              />
            )}
          </div>
          <p className="mt-3">Applications</p>
        </div>
      </div>
      <p className="h-12 max-w-136 text-center" role="status">
        {error ??
          (replaces &&
            "This closes and replaces the Dandelion in Applications.")}
      </p>
    </main>
  );
}

export default Installer;
