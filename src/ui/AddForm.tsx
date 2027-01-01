import { useState } from "react";
import type { FormEvent } from "react";
import { CircleNotchIcon, PlusIcon } from "@phosphor-icons/react";

interface Props {
  onChooseFiles: () => void;
  /** Tells whether the link was added. */
  onAddLink: (link: string) => Promise<boolean>;
}

function AddForm({ onChooseFiles, onAddLink }: Props) {
  const [text, setText] = useState("");
  const [adding, setAdding] = useState(false);
  const link = text.trim();
  const hasLink = link !== "";
  const label = hasLink ? "Add link" : "Add torrent";

  async function addLink(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!hasLink || adding) {
      return;
    }
    setAdding(true);
    if (await onAddLink(link)) {
      setText("");
    }
    setAdding(false);
  }

  return (
    <form
      className={`flex min-w-0 flex-1 items-center gap-2 rounded-lg border ${hasLink ? "border-accent" : "border-transparent"}`}
      onSubmit={addLink}
      aria-busy={adding}
    >
      <input
        className={`min-w-0 flex-1 rounded-lg border px-3 py-1.5 outline-none ${hasLink ? "border-transparent" : "border-neutral-500/40 bg-control focus:border-accent"}`}
        type="text"
        value={text}
        onChange={(event) => setText(event.target.value)}
        readOnly={adding}
        placeholder="Paste a magnet or torrent link"
        aria-label="Magnet or torrent link"
        autoComplete="off"
        spellCheck={false}
      />
      <button
        className="p-2"
        type={hasLink ? "submit" : "button"}
        onClick={hasLink ? undefined : onChooseFiles}
        disabled={adding}
        title={label}
        aria-label={label}
      >
        {adding ? (
          <CircleNotchIcon className="animate-spin" size={20} weight="bold" />
        ) : (
          <PlusIcon size={20} weight="bold" />
        )}
      </button>
    </form>
  );
}

export default AddForm;
