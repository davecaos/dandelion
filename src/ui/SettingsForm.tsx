import type { ComponentProps, FormEvent } from "react";
import { useState } from "react";
import type { TorrentOptions, TorrentSettings } from "../api";
import Button from "../components/Button";
import TextField from "../components/TextField";
import { formatBytes } from "../format";
import FolderPicker from "./FolderPicker";

const KIBIBYTE = 1024;
const MIN_LIMIT_KIB = 16;
// The backend keeps limits in 32 bits.
const MAX_LIMIT_KIB = 4194303;

const LIMITS = [
  { name: "downloadLimit", label: "Download limit" },
  { name: "uploadLimit", label: "Upload limit" },
] as const;

function limitInKib(limit: number | null) {
  return limit === null ? "" : limit / KIBIBYTE;
}

function readLimit(form: FormData, name: string): number | null {
  const value = form.get(name);
  return value === "" ? null : Number(value) * KIBIBYTE;
}

interface Props {
  options: TorrentOptions;
  onChooseFolder: ComponentProps<typeof FolderPicker>["onChooseFolder"];
  onCancel: () => void;
  onSave: (settings: TorrentSettings, folder: string) => void;
}

function SettingsForm({ options, onChooseFolder, onCancel, onSave }: Props) {
  const { settings, files } = options;
  const [folder, setFolder] = useState(options.folder);
  const [chosen, setChosen] = useState(
    () => new Set(settings.onlyFiles ?? files.map((file) => file.id)),
  );
  const allChosen = chosen.size === files.length;

  function toggle(id: number) {
    const next = new Set(chosen);
    if (!next.delete(id)) {
      next.add(id);
    }
    setChosen(next);
  }

  function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    onSave(
      {
        downloadLimit: readLimit(form, "downloadLimit"),
        uploadLimit: readLimit(form, "uploadLimit"),
        onlyFiles: allChosen ? null : [...chosen].sort((a, b) => a - b),
      },
      folder,
    );
  }

  return (
    <form onSubmit={save}>
      {LIMITS.map((limit) => (
        <label key={limit.name} className="mb-2 flex items-center gap-2">
          {limit.label}
          <TextField
            className="ml-auto w-33"
            type="number"
            name={limit.name}
            min={MIN_LIMIT_KIB}
            max={MAX_LIMIT_KIB}
            placeholder="No limit"
            defaultValue={limitInKib(settings[limit.name])}
          />
          KiB/s
        </label>
      ))}
      <h3 className="mt-4 mb-2">Folder</h3>
      <FolderPicker
        folder={folder}
        onChange={setFolder}
        onChooseFolder={onChooseFolder}
      />
      <p className="mb-4 text-sm opacity-70">
        If you change it, the files are moved there. A move cannot be cancelled.
      </p>
      {files.length > 1 && (
        <fieldset className="mb-4 max-h-[35vh] overflow-y-auto rounded-lg border border-line px-3 py-2">
          <legend className="px-0.5">Files to download</legend>
          <label className="flex items-baseline gap-2">
            <input
              className="mx-1"
              type="checkbox"
              checked={allChosen}
              onChange={() =>
                setChosen(new Set(allChosen ? [] : files.map(({ id }) => id)))
              }
            />
            <span className="min-w-0 flex-1 wrap-anywhere">All files</span>
          </label>
          {files.map((file) => (
            <label key={file.id} className="flex items-baseline gap-2">
              <input
                className="mx-1"
                type="checkbox"
                checked={chosen.has(file.id)}
                onChange={() => toggle(file.id)}
              />
              <span className="min-w-0 flex-1 wrap-anywhere">{file.path}</span>
              <span className="shrink-0 text-sm opacity-70">
                {file.downloadedBytes > 0 && file.bytes > 0
                  ? `${((file.downloadedBytes / file.bytes) * 100).toFixed(0)}% · `
                  : ""}
                {formatBytes(file.bytes)}
              </span>
            </label>
          ))}
        </fieldset>
      )}
      <div className="flex justify-end gap-2">
        <Button onClick={onCancel}>Cancel</Button>
        <Button type="submit" disabled={chosen.size === 0}>
          Save
        </Button>
      </div>
    </form>
  );
}

export default SettingsForm;
