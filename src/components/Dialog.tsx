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
      className="dialog"
      aria-labelledby={titleId}
      onCancel={onClose}
    >
      <h2 id={titleId}>{title}</h2>
      <p className="dialog-subtitle" title={subtitle}>
        {subtitle}
      </p>
      {children}
    </dialog>
  );
}

export default Dialog;
