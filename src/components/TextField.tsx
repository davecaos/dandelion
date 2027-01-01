import type { ComponentProps } from "react";

function TextField({ className = "", ...props }: ComponentProps<"input">) {
  return (
    <input
      className={`rounded-lg border border-line bg-control px-3 py-1.5 ${className}`}
      {...props}
    />
  );
}

export default TextField;
