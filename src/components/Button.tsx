import type { ComponentProps } from "react";

interface Props extends ComponentProps<"button"> {
  /** For an action that cannot be undone. */
  danger?: boolean;
}

function Button({
  danger = false,
  type = "button",
  className = "",
  ...props
}: Props) {
  return (
    <button
      type={type}
      className={`${danger ? "text-danger" : ""} ${className}`}
      {...props}
    />
  );
}

export default Button;
