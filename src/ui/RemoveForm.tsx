import Button from "../components/Button";

interface Props {
  /** Whether Dandelion has downloaded anything for this torrent. */
  hasFiles: boolean;
  onCancel: () => void;
  onRemove: (deleteFiles: boolean) => void;
}

function RemoveForm({ hasFiles, onCancel, onRemove }: Props) {
  if (!hasFiles) {
    return (
      <div className="flex justify-end gap-2">
        <Button onClick={onCancel}>Cancel</Button>
        <Button onClick={() => onRemove(false)}>Remove</Button>
      </div>
    );
  }
  return (
    <>
      <p className="mb-4">
        Do you also want to remove the downloaded files? They go to the Trash.
      </p>
      <div className="flex justify-end gap-2">
        <Button onClick={onCancel}>Cancel</Button>
        <Button onClick={() => onRemove(false)}>Only the torrent</Button>
        <Button danger onClick={() => onRemove(true)}>
          Torrent and files
        </Button>
      </div>
    </>
  );
}

export default RemoveForm;
