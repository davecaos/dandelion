import { Fragment } from "react";
import type { Dispatch, SetStateAction } from "react";
import type { SlotMode } from "../api";
import { MODE_COLORS, MODE_LABELS } from "./slotModes";

/** In the order of the columns. `day` is the position in the schedule, which starts on Monday. */
const DAYS = [
  { day: 6, name: "Sunday" },
  { day: 0, name: "Monday" },
  { day: 1, name: "Tuesday" },
  { day: 2, name: "Wednesday" },
  { day: 3, name: "Thursday" },
  { day: 4, name: "Friday" },
  { day: 5, name: "Saturday" },
];
const HALVES = [
  { half: "AM", hint: "Every day before noon", firstHour: 0 },
  { half: "PM", hint: "Every day after noon", firstHour: 12 },
];

const HEADER =
  "justify-center rounded-sm bg-transparent p-0 text-xs shadow-none";

interface Props {
  /** The mode that the hours get when they are painted. */
  brush: SlotMode;
  schedule: SlotMode[][];
  onChange: Dispatch<SetStateAction<SlotMode[][]>>;
}

function ScheduleGrid({ brush, schedule, onChange }: Props) {
  function paint(isPainted: (day: number, hour: number) => boolean) {
    onChange((current) =>
      current.map((hours, day) =>
        hours.map((mode, hour) => (isPainted(day, hour) ? brush : mode)),
      ),
    );
  }

  function paintSlot(day: number, hour: number) {
    paint((d, h) => d === day && h === hour);
  }

  return (
    <fieldset>
      <legend className="sr-only">Weekly schedule</legend>
      <div className="grid grid-cols-[1.75rem_2.5rem_repeat(7,minmax(0,1fr))] gap-0.5 select-none">
        <button
          type="button"
          className="col-span-2 my-0.5 mr-1 justify-center rounded-md border-neutral-500/40 px-0 py-0.5 text-xs hover:border-accent"
          onClick={() => paint(() => true)}
          aria-label="The whole week"
          title="The whole week"
        >
          All
        </button>
        {DAYS.map(({ day, name }) => (
          <button
            key={day}
            type="button"
            className={HEADER}
            onClick={() => paint((d) => d === day)}
            aria-label={`All ${name}`}
            title={`All ${name}`}
          >
            {name.slice(0, 3)}
          </button>
        ))}
        {HALVES.map(({ half, hint, firstHour }) => (
          <Fragment key={half}>
            {half === "PM" && (
              <div className="col-span-full my-1 h-px bg-ink/40" />
            )}
            <button
              type="button"
              className={`${HEADER} row-span-12`}
              onClick={() =>
                paint((_, h) => h >= firstHour && h < firstHour + 12)
              }
              aria-label={hint}
              title={hint}
            >
              {half}
            </button>
            {Array.from({ length: 12 }, (_, index) => {
              const hour = firstHour + index;
              const time = `${String(hour).padStart(2, "0")}:00`;
              return (
                <Fragment key={hour}>
                  <button
                    type="button"
                    className={`${HEADER} h-2.75 text-[0.625rem] tabular-nums`}
                    onClick={() => paint((_, h) => h === hour)}
                    aria-label={`Every day at ${time}`}
                    title={`Every day at ${time}`}
                  >
                    {time}
                  </button>
                  {DAYS.map(({ day, name }) => {
                    const mode = schedule[day][hour];
                    const label = `${name} ${time}, ${MODE_LABELS[mode]}`;
                    return (
                      <button
                        key={day}
                        type="button"
                        className={`h-2.75 scroll-mb-28 rounded-[3px] p-0 shadow-none ${MODE_COLORS[mode]}`}
                        onClick={() => paintSlot(day, hour)}
                        onPointerDown={() => paintSlot(day, hour)}
                        onPointerEnter={(event) => {
                          if (event.buttons === 1) {
                            paintSlot(day, hour);
                          }
                        }}
                        aria-label={label}
                        title={label}
                      />
                    );
                  })}
                </Fragment>
              );
            })}
          </Fragment>
        ))}
      </div>
    </fieldset>
  );
}

export default ScheduleGrid;
