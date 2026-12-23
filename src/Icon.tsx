const PATHS = {
  up: "M8 13V3M3.5 7.5 8 3l4.5 4.5",
  refresh: "M13 8a5 5 0 1 1-1.6-3.7M13 2v3h-3",
  newFolder: "M1.5 12.5v-9h4l1.5 2h7.5v7zM8 7.5v3M6.5 9h3",
  folder: "M1.5 12.5v-9h4l1.5 2h7.5v7z",
  tree: "M2 3h5M4 3v9.5h4M4 7.5h4M9 7.5h5M9 12.5h5",
  file: "M3.5 1.5h6l3 3v10h-9zM9.5 1.5v3h3",
  lock: "M3.5 7h9v7h-9zM5.5 7V4.5a2.5 2.5 0 0 1 5 0V7",
  unlock: "M3.5 7h9v7h-9zM5.5 7V4.5a2.5 2.5 0 0 1 4.8-1",
  close: "m4 4 8 8m0-8-8 8",
  add: "M8 3v10M3 8h10",
  pause: "M5.5 3.5v9M10.5 3.5v9",
  play: "M5 3v10l8-5z",
  chevron: "m6 4 4 4-4 4",
  desktop: "M1.5 2.5h13v8.5h-13zM5.5 14h5M8 11v3",
  downloads: "M8 2v8M4.5 6.5 8 10l3.5-3.5M2.5 13.5h11",
  documents: "M3.5 1.5h6l3 3v10h-9zM5.5 7h5M5.5 9.5h5M5.5 12h3",
  pictures: "M1.5 3h13v10h-13zM2 11.5l4-4 3 3 2-2 3 3M10.5 6h.01",
  music: "M6 12V3.5l7-1.5v8.5M6 12a2 1.5 0 1 1-4 0 2 1.5 0 0 1 4 0zM13 10.5a2 1.5 0 1 1-4 0 2 1.5 0 0 1 4 0z",
  videos: "M1.5 3h13v10h-13zM6.5 5.5v5l4-2.5z",
  drive: "M1.5 9.5h13V13h-13zM1.5 9.5l2-6h9l2 6M12 11.2h.01",
};

export type IconName = keyof typeof PATHS;

export const Icon = ({ name }: { name: IconName }) => (
  <svg className={`icon icon-${name}`} viewBox="0 0 16 16" aria-hidden="true">
    <path d={PATHS[name]} />
  </svg>
);
