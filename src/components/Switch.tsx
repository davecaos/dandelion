interface Props {
  checked: boolean;
  onChange: (checked: boolean) => void;
  /** What it turns on and off, for screen readers. */
  label: string;
  onText: string;
  offText: string;
}

function Switch({ checked, onChange, label, onText, offText }: Props) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className={`group relative grid h-6 rounded-full border-0 p-0 text-xs text-white shadow-none inset-shadow-sm inset-shadow-black/25 ring-ink ring-offset-2 ring-offset-page transition-colors duration-200 focus-visible:ring-2 ${checked ? "bg-accent" : "bg-paused"}`}
      onClick={() => onChange(!checked)}
    >
      {/* Both texts are laid out, so that the width does not depend on the state. */}
      <span
        className={`col-start-1 row-start-1 justify-self-start pr-7 pl-2.5 transition-opacity duration-200 ${checked ? "" : "opacity-0"}`}
      >
        {onText}
      </span>
      <span
        className={`col-start-1 row-start-1 justify-self-end pr-2.5 pl-7 transition-opacity duration-200 ${checked ? "opacity-0" : ""}`}
      >
        {offText}
      </span>
      <span
        className={`absolute top-1 h-4 w-4 rounded-full bg-linear-to-b from-white to-neutral-200 shadow-[0_1px_3px_rgb(0_0_0/0.45)] transition-all duration-200 ease-out group-active:w-5 ${checked ? "left-[calc(100%-1.25rem)] group-active:left-[calc(100%-1.5rem)]" : "left-1"}`}
      />
    </button>
  );
}

export default Switch;
