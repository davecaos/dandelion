import type { ReactNode } from "react";

interface Props {
  icon: ReactNode;
  title: string;
  tooltip: string;
  onClick: () => void;
  /** Buttons shown over the row. Clicking one does not click the row. */
  actions: ReactNode;
  children: ReactNode;
}

function Row({ icon, title, tooltip, onClick, actions, children }: Props) {
  return (
    <div className="group relative">
      <button
        type="button"
        className="w-full gap-3.5 py-3 pr-46 pl-4 text-left font-normal group-hover:border-transparent group-hover:bg-neutral-500/25 focus-visible:border-accent"
        onClick={onClick}
        title={tooltip}
      >
        {icon}
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium" title={title}>
            {title}
          </span>
          {children}
        </span>
      </button>
      {/* Lets clicks between its buttons reach the row. */}
      <div className="pointer-events-none absolute top-1/2 right-4 flex -translate-y-1/2 gap-1 *:pointer-events-auto *:bg-transparent *:shadow-none *:hover:border-transparent *:hover:bg-neutral-500/25">
        {actions}
      </div>
    </div>
  );
}

export default Row;
