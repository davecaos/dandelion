import type { ReactNode } from "react";

interface Props {
  className: string;
  icon: ReactNode;
  title: string;
  tooltip: string;
  onClick: () => void;
  /** Buttons shown over the row. Clicking one does not click the row. */
  actions: ReactNode;
  children: ReactNode;
}

function Row({
  className,
  icon,
  title,
  tooltip,
  onClick,
  actions,
  children,
}: Props) {
  return (
    <li className={`row ${className}`}>
      <button className="row-main" onClick={onClick} title={tooltip}>
        {icon}
        <span className="row-content">
          <span className="row-title" title={title}>
            {title}
          </span>
          {children}
        </span>
      </button>
      <div className="row-actions">{actions}</div>
    </li>
  );
}

export default Row;
