const PATHS = {
  up: "M8 13V3M3.5 7.5 8 3l4.5 4.5",
  refresh: "M13 8a5 5 0 1 1-1.6-3.7M13 2v3h-3",
  newFolder: "M1.5 12.5v-9h4l1.5 2h7.5v7zM8 7.5v3M6.5 9h3",
  folder: "M1.5 12.5v-9h4l1.5 2h7.5v7z",
  file: "M3.5 1.5h6l3 3v10h-9zM9.5 1.5v3h3",
  lock: "M3.5 7h9v7h-9zM5.5 7V4.5a2.5 2.5 0 0 1 5 0V7",
  unlock: "M3.5 7h9v7h-9zM5.5 7V4.5a2.5 2.5 0 0 1 4.8-1",
  close: "m4 4 8 8m0-8-8 8",
};

export type IconName = keyof typeof PATHS;

export const Icon = ({ name }: { name: IconName }) => (
  <svg className={`icon icon-${name}`} viewBox="0 0 16 16" aria-hidden="true">
    <path d={PATHS[name]} />
  </svg>
);
