import { useState } from "react";
import type { ComponentProps } from "react";
import Button from "../components/Button";
import FolderPicker from "./FolderPicker";

interface Props {
  defaultFolder: string;
  onChooseFolder: ComponentProps<typeof FolderPicker>["onChooseFolder"];
  onSave: (folder: string) => Promise<void>;
}

function FolderForm({ defaultFolder, onChooseFolder, onSave }: Props) {
  const [folder, setFolder] = useState(defaultFolder);
  const [error, setError] = useState<string | null>(null);

  async function save() {
    setError(null);
    try {
      await onSave(folder);
    } catch (cause) {
      setError(String(cause));
    }
  }

  return (
    <>
      <FolderPicker
        folder={folder}
        onChange={setFolder}
        onChooseFolder={onChooseFolder}
      />
      {error !== null && (
        <p className="wrap-anywhere text-danger" role="alert">
          {error}
        </p>
      )}
      <div className="mt-5 flex items-center justify-between gap-4">
        <p className="text-sm opacity-70">
          You can change it later in the preferences.
        </p>
        <Button className="shrink-0" onClick={save}>
          Use this folder
        </Button>
      </div>
    </>
  );
}

export default FolderForm;
