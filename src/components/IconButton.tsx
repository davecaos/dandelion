import type { ComponentProps } from "react";

interface Props extends ComponentProps<"button"> {
  /** What it does, for the tooltip and for screen readers. */
  label: string;
}

function IconButton({ label, type = "button", ...props }: Props) {
  return (
    <button
      type={type}
      className="p-2"
      title={label}
      aria-label={label}
      {...props}
    />
  );
}

export default IconButton;
