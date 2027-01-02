import { MagnifyingGlassIcon, XIcon } from "@phosphor-icons/react";
import type { RefObject } from "react";
import type { Torrent } from "../api";

export type TorrentFilter =
  "all" | "downloading" | "seeding" | "paused" | "errors";

export function matchesFilter(torrent: Torrent, filter: TorrentFilter) {
  switch (filter) {
    case "all":
      return true;
    case "downloading":
      return [
        "downloading",
        "checking",
        "queued",
        "scheduled",
        "searching",
        "moving",
      ].includes(torrent.state);
    case "seeding":
      return torrent.state === "seeding";
    case "paused":
      return torrent.state === "paused";
    case "errors":
      return torrent.state === "error" || torrent.state === "asking";
  }
}

const FILTERS: { value: TorrentFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "downloading", label: "Downloading" },
  { value: "seeding", label: "Seeding" },
  { value: "paused", label: "Paused" },
  { value: "errors", label: "Attention" },
];

interface Props {
  torrents: Torrent[];
  query: string;
  filter: TorrentFilter;
  searchInputRef: RefObject<HTMLInputElement | null>;
  onQueryChange: (query: string) => void;
  onFilterChange: (filter: TorrentFilter) => void;
}

function FilterBar({
  torrents,
  query,
  filter,
  searchInputRef,
  onQueryChange,
  onFilterChange,
}: Props) {
  return (
    <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
      <div
        className="flex flex-wrap items-center gap-1.5"
        role="tablist"
        aria-label="Filter torrents"
      >
        {FILTERS.map(({ value, label }) => {
          const count =
            value === "all"
              ? torrents.length
              : torrents.filter((t) => matchesFilter(t, value)).length;
          const active = filter === value;
          return (
            <button
              key={value}
              type="button"
              role="tab"
              aria-selected={active}
              className={`rounded-full px-3 py-1 text-xs shadow-none ${
                active
                  ? "border-accent bg-accent text-white hover:border-accent"
                  : "border-line bg-control opacity-80 hover:opacity-100"
              }`}
              onClick={() => onFilterChange(value)}
            >
              {label}
              <span className="ml-1 opacity-75">{count}</span>
            </button>
          );
        })}
      </div>
      <div className="relative flex min-w-48 items-center">
        <MagnifyingGlassIcon
          className="pointer-events-none absolute left-2.5 opacity-60"
          size={15}
        />
        <input
          ref={searchInputRef}
          type="search"
          value={query}
          onChange={(event) => onQueryChange(event.target.value)}
          placeholder="Filter by name…"
          aria-label="Filter torrents by name"
          className="w-full rounded-lg border border-line bg-control py-1 pr-7 pl-8 text-sm outline-none focus:border-accent"
        />
        {query !== "" && (
          <button
            type="button"
            className="absolute right-1.5 rounded-sm border-0 bg-transparent p-0.5 opacity-60 shadow-none hover:opacity-100"
            onClick={() => onQueryChange("")}
            aria-label="Clear filter"
          >
            <XIcon size={14} />
          </button>
        )}
      </div>
    </div>
  );
}

export default FilterBar;
