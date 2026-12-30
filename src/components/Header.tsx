import type { ReactNode } from "react";

interface Props {
  icon: ReactNode;
  title: string;
  actions: ReactNode;
}

function Header({ icon, title, actions }: Props) {
  return (
    <header className="flex items-center justify-between px-8 py-4">
      <h1 className="flex items-center gap-1.5 text-2xl font-bold">
        {icon}
        {title}
      </h1>
      {actions}
    </header>
  );
}

export default Header;
