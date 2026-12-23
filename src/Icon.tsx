const PATHS = {
  check: "M8 14.5a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13zM5.2 8.2l2 2 3.6-4",
  warning: "M8 2 1.5 13.5h13zM8 6.5v3.2M8 11.6h.01",
  more: "M3.5 8h.01M8 8h.01M12.5 8h.01",
  edit: "M3 13l.7-3L10.5 3.2l2.3 2.3L6 12.3zM9 4.7 11.3 7",
  link: "M6.8 9.2a2.6 2.6 0 0 0 3.7 0l2.3-2.3a2.6 2.6 0 0 0-3.7-3.7L8 4.3M9.2 6.8a2.6 2.6 0 0 0-3.7 0L3.2 9.1a2.6 2.6 0 0 0 3.7 3.7L8 11.7",
  up: "M8 13V3M3.5 7.5 8 3l4.5 4.5",
  refresh: "M13 8a5 5 0 1 1-1.6-3.7M13 2v3h-3",
  newFolder: "M1.5 12.5v-9h4l1.5 2h7.5v7zM8 7.5v3M6.5 9h3",
  folder: "M1.5 12.5v-9h4l1.5 2h7.5v7z",
  tree: "M2 3h5M4 3v9.5h4M4 7.5h4M9 7.5h5M9 12.5h5",
  file: "M3.5 1.5h6l3 3v10h-9zM9.5 1.5v3h3",
  code: "M3.5 1.5h6l3 3v10h-9zM9.5 1.5v3h3M7 8 5.5 9.75 7 11.5M9 8l1.5 1.75L9 11.5",
  archive: "M3.5 1.5h9v13h-9zM8 1.5v1.5M8 4.5V6M8 7.5V9M7 10.5h2V12H7z",
  server: "M2 2.5h12v4.5H2zM2 9h12v4.5H2zM4.5 4.75h.01M4.5 11.25h.01M8.5 4.75H12M8.5 11.25H12",
  computer: "M2.5 3h11v7.5h-11zM1 13h14",
  upload: "M3 8h10M9 4l4 4-4 4",
  download: "M13 8H3M7 4 3 8l4 4",
  sync: "M2.5 6.5h10M9.5 3.5l3 3M13.5 9.5h-10M6.5 12.5l-3-3",
  expand: "m4 10 4-4 4 4",
  lock: "M3.5 7h9v7h-9zM5.5 7V4.5a2.5 2.5 0 0 1 5 0V7",
  unlock: "M3.5 7h9v7h-9zM5.5 7V4.5a2.5 2.5 0 0 1 4.8-1",
  close: "m4 4 8 8m0-8-8 8",
  add: "M8 3v10M3 8h10",
  pause: "M5.5 3.5v9M10.5 3.5v9",
  play: "M5 3v10l8-5z",
  chevron: "m6 4 4 4-4 4",
  search: "M7 11.5a4.5 4.5 0 1 0 0-9 4.5 4.5 0 0 0 0 9zM10.3 10.3l3.7 3.7",
  settings: "M2 4.5h6M11.5 4.5H14M2 11.5h2.5M8 11.5h6M9.75 6.25a1.75 1.75 0 1 0 0-3.5 1.75 1.75 0 0 0 0 3.5zM6.25 13.25a1.75 1.75 0 1 0 0-3.5 1.75 1.75 0 0 0 0 3.5z",
  help: "M8 14.5a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13zM6 6.2a2 2 0 1 1 3 1.7c-.7.4-1 .8-1 1.4M8 11.3h.01",
  desktop: "M1.5 2.5h13v8.5h-13zM5.5 14h5M8 11v3",
  downloads: "M8 2v8M4.5 6.5 8 10l3.5-3.5M2.5 13.5h11",
  documents: "M3.5 1.5h6l3 3v10h-9zM5.5 7h5M5.5 9.5h5M5.5 12h3",
  pictures: "M1.5 3h13v10h-13zM2 11.5l4-4 3 3 2-2 3 3M10.5 6h.01",
  music:
    "M6 12V3.5l7-1.5v8.5M6 12a2 1.5 0 1 1-4 0 2 1.5 0 0 1 4 0zM13 10.5a2 1.5 0 1 1-4 0 2 1.5 0 0 1 4 0z",
  videos: "M1.5 3h13v10h-13zM6.5 5.5v5l4-2.5z",
  star: "m8 1.8 1.9 4 4.3.5-3.2 3 .9 4.3L8 11.4l-3.9 2.2.9-4.3-3.2-3 4.3-.5z",
  columns: "M2 2.5h12v11H2zM6 2.5v11M10 2.5v11",
  compare: "M2 3h4.5v10H2zM9.5 3H14v10H9.5zM8 1.5v13",
  clock: "M8 14.5a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13zM8 4.5V8l2.5 1.5",
  find: "M1.5 12V3.5h3.5l1.5 2H13M9.8 13a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM12 12.2l2.3 2.3",
  shared: "M5.5 7.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM1 13.5c0-2.5 2-4 4.5-4s4.5 1.5 4.5 4M10.5 2.7a2.5 2.5 0 0 1 0 4.6M12 9.8c1.8.5 3 1.8 3 3.7",
  eye: "M1 8s2.5-4.5 7-4.5S15 8 15 8s-2.5 4.5-7 4.5S1 8 1 8zM8 10a2 2 0 1 0 0-4 2 2 0 0 0 0 4z",
  drive: "M1.5 9.5h13V13h-13zM1.5 9.5l2-6h9l2 6M12 11.2h.01",
};

export type IconName = keyof typeof PATHS;

export const Icon = ({ name }: { name: IconName }) => (
  <svg className={`icon icon-${name}`} viewBox="0 0 16 16" aria-hidden="true">
    <path d={PATHS[name]} />
  </svg>
);

const KINDS: [IconName, string][] = [
  ["pictures", "png jpg jpeg gif webp svg bmp ico tif tiff psd ai"],
  ["music", "mp3 wav flac ogg m4a aac"],
  ["videos", "mp4 mkv avi mov webm wmv"],
  ["documents", "pdf doc docx odt rtf txt md xls xlsx ods csv ppt pptx odp log"],
  ["archive", "zip rar 7z gz tar tgz bz2 xz iso"],
  [
    "code",
    "html htm css scss js mjs ts tsx jsx php py rb java c cpp cs h rs go json xml yml yaml sql sh bat ps1 ini conf env htaccess",
  ],
];
const BY_EXTENSION = new Map(
  KINDS.flatMap(([icon, list]) => list.split(" ").map((e) => [e, icon] as const)),
);

/** Icono según la extensión del archivo. */
export const fileIcon = (name: string): IconName =>
  BY_EXTENSION.get(name.slice(name.lastIndexOf(".") + 1).toLowerCase()) ?? "file";
