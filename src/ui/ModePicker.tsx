import type { SlotMode } from "../api";
import { MODE_COLORS, MODE_LABELS } from "./slotModes";

const MODES: { mode: SlotMode; hint: string }[] = [
  { mode: "active", hint: "Download and seed at full speed" },
  { mode: "slow", hint: "Download and seed at reduced speed" },
  { mode: "seeding", hint: "Only seed" },
  { mode: "downloading", hint: "Only download" },
  { mode: "off", hint: "Neither download nor seed" },
];

interface Props {
  mode: SlotMode;
  onChange: (mode: SlotMode) => void;
}

function ModePicker({ mode: chosen, onChange }: Props) {
  return (
    <fieldset className="mb-3 grid grid-cols-5 gap-2">
      <legend className="sr-only">Mode to paint the hours with</legend>
      {MODES.map(({ mode, hint }) => (
        <label
          key={mode}
          className={`relative rounded-sm px-1 py-1 text-center text-xs font-medium text-white ring-ink ring-offset-2 ring-offset-page has-checked:ring-2 ${MODE_COLORS[mode]}`}
          title={hint}
        >
          <input
            type="radio"
            name="mode"
            className="sr-only"
            checked={chosen === mode}
            onChange={() => onChange(mode)}
          />
          {MODE_LABELS[mode]}
        </label>
      ))}
    </fieldset>
  );
}

export default ModePicker;
