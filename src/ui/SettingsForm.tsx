import { useState } from "react";
import type { FormEvent } from "react";
import type { TorrentOptions, TorrentSettings } from "../api";
import { formatBytes } from "../format";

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
  onCancel: () => void;
  onSave: (settings: TorrentSettings) => void;
}

function SettingsForm({ options, onCancel, onSave }: Props) {
  const { settings, files } = options;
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
    onSave({
      downloadLimit: readLimit(form, "downloadLimit"),
      uploadLimit: readLimit(form, "uploadLimit"),
      onlyFiles: allChosen ? null : [...chosen].sort((a, b) => a - b),
    });
  }

  return (
    <form onSubmit={save}>
      {LIMITS.map((limit) => (
        <label key={limit.name} className="mb-2 flex items-center gap-2">
          {limit.label}
          <input
            className="ml-auto w-33 rounded-md border border-neutral-500/40 bg-control px-2 py-1.5"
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
      <p className="mb-4 text-sm opacity-70">
        Changing a limit checks the files again before the torrent goes on.
      </p>
      {files.length > 1 && (
        <fieldset className="mb-4 max-h-[35vh] overflow-y-auto rounded-lg border border-neutral-500/40 px-3 py-2">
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
                {formatBytes(file.bytes)}
              </span>
            </label>
          ))}
        </fieldset>
      )}
      <div className="flex justify-end gap-2">
        <button type="button" onClick={onCancel}>
          Cancel
        </button>
        <button type="submit" disabled={chosen.size === 0}>
          Save
        </button>
      </div>
    </form>
  );
}

export default SettingsForm;
