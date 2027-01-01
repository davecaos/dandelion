import type { ComponentProps } from "react";

function Select({ className = "", ...props }: ComponentProps<"select">) {
  return (
    <select
      className={`rounded-lg border border-line bg-control px-3 py-1.5 ${className}`}
      {...props}
    />
  );
}

export default Select;
