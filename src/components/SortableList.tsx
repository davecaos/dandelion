import type { KeyboardEvent, MouseEvent, PointerEvent, ReactNode } from "react";
import { useEffect, useEffectEvent, useRef, useState } from "react";

/** How many pixels the pointer moves before a click becomes a drag. */
const DRAG_THRESHOLD = 5;
/** How close to the edge of the scroller the pointer scrolls it, in pixels. */
const SCROLL_EDGE = 40;
/** In pixels per frame. */
const SCROLL_STEP = 8;

interface Item {
  id: string;
  content: ReactNode;
}

interface Props {
  items: Item[];
  /** `index` is the place of the item once it has moved. */
  onMove: (id: string, index: number) => void;
}

interface Grab {
  id: string;
  /** Where the pointer was. */
  y: number;
  /** Where the list was, which changes when it scrolls. */
  listTop: number;
}

interface Drag {
  /** How far the item is from its place, in pixels. */
  offset: number;
  /** The place it would drop into. */
  to: number;
  /** How far the items it passes move away, in pixels. */
  room: number;
}

function middle(row: HTMLElement) {
  return row.offsetTop + row.offsetHeight / 2;
}

/**
 * A list whose items are dragged to another place, or moved with Alt and the up and down arrows.
 * Its parent has to be the element that scrolls.
 */
function SortableList({ items, onMove }: Props) {
  const list = useRef<HTMLUListElement>(null);
  const [grab, setGrab] = useState<Grab | null>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  /** Whether the pointer moved the item, so the click that comes after it is not one. */
  const dragged = useRef(false);
  const from = items.findIndex(({ id }) => id === grab?.id);

  /** `null` when the item is no longer in the list. */
  function dragTo(pointerY: number, { y, listTop }: Grab): Drag | null {
    if (from === -1) {
      return null;
    }
    const rows = Array.from(list.current!.children) as HTMLElement[];
    const row = rows[from];
    const first = rows[0];
    const last = rows[rows.length - 1];
    const scrolled = listTop - list.current!.getBoundingClientRect().top;
    const highest = first.offsetTop - row.offsetTop;
    const lowest =
      last.offsetTop + last.offsetHeight - row.offsetTop - row.offsetHeight;
    const offset = Math.min(Math.max(pointerY - y + scrolled, highest), lowest);
    const top = row.offsetTop + offset;
    const bottom = top + row.offsetHeight;
    const above = rows.filter((other, index) =>
      index < from
        ? middle(other) < top
        : index > from && middle(other) < bottom,
    );
    const gap =
      rows.length > 1
        ? rows[1].offsetTop - first.offsetTop - first.offsetHeight
        : 0;
    return { offset, to: above.length, room: row.offsetHeight + gap };
  }

  const follow = useEffectEvent((pointerY: number, grab: Grab) =>
    setDrag(dragTo(pointerY, grab)),
  );

  const drop = useEffectEvent((pointerY: number, grab: Grab) => {
    const last = dragTo(pointerY, grab);
    if (last !== null && last.to !== from) {
      onMove(grab.id, last.to);
    }
  });

  useEffect(() => {
    if (grab === null) {
      return;
    }
    const grabbed = grab;
    const scroller = list.current!.parentElement!;
    let pointerY = grabbed.y;
    let frame = 0;

    function scrollAtTheEdges() {
      const { top, bottom } = scroller.getBoundingClientRect();
      const before = scroller.scrollTop;
      if (pointerY < top + SCROLL_EDGE) {
        scroller.scrollTop -= SCROLL_STEP;
      } else if (pointerY > bottom - SCROLL_EDGE) {
        scroller.scrollTop += SCROLL_STEP;
      }
      if (scroller.scrollTop !== before) {
        follow(pointerY, grabbed);
      }
      frame = requestAnimationFrame(scrollAtTheEdges);
    }

    function move(event: globalThis.PointerEvent) {
      pointerY = event.clientY;
      if (
        !dragged.current &&
        Math.abs(pointerY - grabbed.y) >= DRAG_THRESHOLD
      ) {
        dragged.current = true;
        frame = requestAnimationFrame(scrollAtTheEdges);
      }
      if (dragged.current) {
        follow(pointerY, grabbed);
      }
    }

    function release() {
      setGrab(null);
      setDrag(null);
    }

    function dropOrClick(event: globalThis.PointerEvent) {
      if (dragged.current) {
        drop(event.clientY, grabbed);
      }
      release();
    }

    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", dropOrClick);
    window.addEventListener("pointercancel", release);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", dropOrClick);
      window.removeEventListener("pointercancel", release);
    };
  }, [grab]);

  function take(event: PointerEvent, id: string) {
    if (event.button === 0 && !event.ctrlKey) {
      dragged.current = false;
      setGrab({
        id,
        y: event.clientY,
        listTop: list.current!.getBoundingClientRect().top,
      });
    }
  }

  function ignoreClickAfterDrag(event: MouseEvent) {
    // A click with no pointer comes from the keyboard.
    if (dragged.current && event.detail !== 0) {
      event.stopPropagation();
    }
  }

  function moveWithKeys(event: KeyboardEvent, id: string, index: number) {
    const step = { ArrowUp: -1, ArrowDown: 1 }[event.key];
    if (event.altKey && step !== undefined) {
      event.preventDefault();
      if (items[index + step] !== undefined) {
        onMove(id, index + step);
      }
    }
  }

  function look(index: number) {
    if (drag === null) {
      return {};
    }
    if (index === from) {
      return {
        className: "relative z-10 rounded-lg bg-page shadow-lg",
        style: { translate: `0 ${drag.offset}px` },
      };
    }
    const passedDown = index > from && index <= drag.to;
    const passedUp = index < from && index >= drag.to;
    const shift = passedDown ? -drag.room : passedUp ? drag.room : 0;
    return {
      className: "transition-transform",
      style: { translate: `0 ${shift}px` },
    };
  }

  return (
    <ul
      ref={list}
      className={`space-y-3 select-none ${drag === null ? "" : "**:cursor-grabbing"}`}
      onClickCapture={ignoreClickAfterDrag}
    >
      {items.map(({ id, content }, index) => (
        <li
          key={id}
          {...look(index)}
          onPointerDown={(event) => take(event, id)}
          onKeyDown={(event) => moveWithKeys(event, id, index)}
        >
          {content}
        </li>
      ))}
    </ul>
  );
}

export default SortableList;
