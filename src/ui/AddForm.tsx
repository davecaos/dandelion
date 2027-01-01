import { useState } from "react";
import type { FormEvent } from "react";
import { CircleNotchIcon, PlusIcon } from "@phosphor-icons/react";
import IconButton from "../components/IconButton";
import TextField from "../components/TextField";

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
      className={`flex min-w-0 flex-1 items-center gap-2 rounded-lg outline-offset-4 outline-accent ${hasLink ? "outline-2" : ""}`}
      onSubmit={addLink}
      aria-busy={adding}
    >
      <TextField
        className={`min-w-0 flex-1 outline-none ${hasLink ? "" : "focus:border-accent"}`}
        type="text"
        value={text}
        onChange={(event) => setText(event.target.value)}
        readOnly={adding}
        placeholder="Paste a magnet or torrent link"
        aria-label="Magnet or torrent link"
        autoComplete="off"
        spellCheck={false}
      />
      <IconButton
        label={label}
        type={hasLink ? "submit" : "button"}
        onClick={hasLink ? undefined : onChooseFiles}
        disabled={adding}
      >
        {adding ? (
          <CircleNotchIcon className="animate-spin" size={20} weight="bold" />
        ) : (
          <PlusIcon size={20} weight="bold" />
        )}
      </IconButton>
    </form>
  );
}

export default AddForm;
