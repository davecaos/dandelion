import { useEffect, useId, useRef } from "react";
import type { KeyboardEvent, ReactNode, SyntheticEvent } from "react";

interface Props {
  title: string;
  subtitle?: string;
  /** Called on Escape. Without it, Escape does nothing. */
  onClose?: () => void;
  ignoresKeyboard?: boolean;
  wide?: boolean;
  children: ReactNode;
}

function ignore(event: SyntheticEvent) {
  event.preventDefault();
}

function Dialog({
  title,
  subtitle,
  onClose,
  ignoresKeyboard = false,
  wide = false,
  children,
}: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();

  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  function filterKeys(event: KeyboardEvent) {
    if (ignoresKeyboard || (!onClose && event.key === "Escape")) {
      event.preventDefault();
    }
  }

  return (
    <dialog
      ref={dialog}
      className={`${wide ? "w-150" : "w-120"} m-auto max-w-[calc(100vw-3rem)] rounded-xl bg-page px-6 py-5 text-inherit shadow-[0_8px_32px_rgb(0_0_0/0.35)] backdrop:bg-black/40`}
      aria-labelledby={titleId}
      onCancel={onClose ?? ignore}
      onKeyDown={filterKeys}
    >
      <div className="mb-4">
        <h2 id={titleId} className="text-lg/6 font-bold">
          {title}
        </h2>
        {subtitle !== undefined && (
          <p className="truncate opacity-70" title={subtitle}>
            {subtitle}
          </p>
        )}
      </div>
      {children}
    </dialog>
  );
}

export default Dialog;
