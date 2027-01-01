import Button from "../components/Button";

interface Props {
  /** Which files are already there, as Rust tells it. */
  reason: string;
  onCancel: () => void;
  onRemove: () => void;
  onChooseFolder: () => void;
  onReuse: () => void;
}

function ExistingFilesForm({
  reason,
  onCancel,
  onRemove,
  onChooseFolder,
  onReuse,
}: Props) {
  return (
    <>
      <p className="mb-2 wrap-anywhere">{reason}.</p>
      <p className="mb-4">
        If you reuse what is there, Dandelion keeps the parts that match the
        torrent and overwrites the rest.
      </p>
      <div className="flex flex-wrap justify-end gap-2">
        <Button onClick={onCancel}>Decide later</Button>
        <Button onClick={onRemove}>Remove torrent</Button>
        <Button onClick={onChooseFolder}>Change folder</Button>
        <Button danger onClick={onReuse}>
          Reuse
        </Button>
      </div>
    </>
  );
}

export default ExistingFilesForm;
