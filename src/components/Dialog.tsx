import { useEffect, useId, useRef } from "react";
import type { ReactNode } from "react";

interface Props {
  title: string;
  subtitle: string;
  onClose: () => void;
  children: ReactNode;
}

function Dialog({ title, subtitle, onClose, children }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();

  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  return (
    <dialog
      ref={dialog}
      className="m-auto w-120 max-w-[calc(100vw-3rem)] rounded-xl bg-page px-6 py-5 text-inherit shadow-[0_8px_32px_rgb(0_0_0/0.35)] backdrop:bg-black/40"
      aria-labelledby={titleId}
      onCancel={onClose}
    >
      <h2 id={titleId} className="text-lg/6 font-bold">
        {title}
      </h2>
      <p className="mb-4 truncate opacity-70" title={subtitle}>
        {subtitle}
      </p>
      {children}
    </dialog>
  );
}

export default Dialog;
