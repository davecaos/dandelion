import { FolderIcon } from "@phosphor-icons/react";
import Button from "../components/Button";

interface Props {
  /** `null` means the Downloads folder of the system. */
  folder: string | null;
  onChange: (folder: string) => void;
  /** Lets the user pick a folder, starting at `current`. */
  onChooseFolder: (
    current: string | null,
    onChosen: (folder: string) => void,
  ) => void;
}

function FolderPicker({ folder, onChange, onChooseFolder }: Props) {
  return (
    <div className="mb-2 flex items-center gap-2">
      <div className="flex min-w-0 flex-1 items-center gap-2 rounded-lg border border-line bg-control px-3 py-2">
        <FolderIcon className="shrink-0" size={20} />
        <span className="min-w-0 wrap-anywhere">
          {folder ?? "The Downloads folder of the system"}
        </span>
      </div>
      <Button
        className="shrink-0"
        onClick={() => onChooseFolder(folder, onChange)}
      >
        Change folder
      </Button>
    </div>
  );
}

export default FolderPicker;
