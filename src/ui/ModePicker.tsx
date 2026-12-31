import type { SlotMode } from "../api";
import { MODE_COLORS, MODE_LABELS } from "./slotModes";

const MODES: { mode: SlotMode; hint: string }[] = [
  { mode: "active", hint: "Download and seed" },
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
    <fieldset className="mb-3 grid grid-cols-4 gap-3">
      <legend className="sr-only">Mode to paint the hours with</legend>
      {MODES.map(({ mode, hint }) => (
        <label
          key={mode}
          className={`relative rounded-sm py-0.5 text-center text-sm font-medium text-white ring-ink ring-offset-2 ring-offset-page has-checked:ring-2 ${MODE_COLORS[mode]}`}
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
