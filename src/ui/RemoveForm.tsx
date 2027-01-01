import Button from "../components/Button";

interface Props {
  onCancel: () => void;
  onRemove: (deleteFiles: boolean) => void;
}

function RemoveForm({ onCancel, onRemove }: Props) {
  return (
    <>
      <p className="mb-4">
        Do you also want to delete the downloaded files? They are deleted for
        good, without going to the Trash.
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
