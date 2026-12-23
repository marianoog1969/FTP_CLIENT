// Llamadas al motor en Rust. Los tipos reflejan los de src-tauri/src.
import { invoke } from "@tauri-apps/api/core";

export type Protocol = "sftp" | "ftps" | "ftpsImplicit" | "ftp";
export type Direction = "upload" | "download";
export type OnConflict = "overwrite" | "skip";

export interface ConnectParams {
  protocol: Protocol;
  host: string;
  port: number;
  user: string;
  password: string;
  keyFile: string | null;
}

export interface Entry {
  name: string;
  kind: "dir" | "file" | "link";
  isLink: boolean;
  size: number;
  modified: number | null;
  permissions: string | null;
  hidden: boolean;
}

export type Side = "local" | "remote";

export interface Listing {
  path: string;
  entries: Entry[];
  /** Se puede fiar de las fechas para comparar. */
  exactTimes: boolean;
}

export interface Untrusted {
  kind: "untrusted";
  subject: "certificate" | "hostKey";
  host: string;
  fingerprint: string;
  previous: string | null;
  detail: string;
}

export type AppError =
  | Untrusted
  | { kind: "auth" | "lost" | "other"; message: string }
  | { kind: "cancelled" }
  | { kind: "cannotResume" };

export interface Prepared {
  id: number;
  files: number;
  bytes: number;
  conflicts: string[];
}

export interface Progress {
  /** Archivos que se están copiando a la vez. */
  current: string[];
  filesDone: number;
  filesTotal: number;
  bytesDone: number;
  bytesTotal: number;
  speed: number | null;
  notice: string | null;
}

export interface Job {
  id: number;
  tab: number;
  host: string;
  direction: Direction;
  label: string;
  target: string;
  state: "waiting" | "running" | "paused" | "done" | "failed" | "cancelled";
  progress: Progress | null;
  copied: number;
  skipped: number;
  failed: number;
  problems: string[];
  error: string | null;
  seconds: number;
}

/** Transferencia ya terminada, en el historial. */
export interface HistoryRecord {
  time: number;
  host: string;
  direction: Direction;
  label: string;
  target: string;
  state: Job["state"];
  copied: number;
  skipped: number;
  failed: number;
  bytes: number;
  seconds: number;
  /** Solo los primeros. */
  files: string[];
  problems: string[];
}

/** Sigue en la cola o se puede continuar. */
export const isOpen = (job: Job) => ["waiting", "running", "paused"].includes(job.state);
export const canRetry = (job: Job) =>
  job.state === "failed" || (job.state === "done" && job.failed > 0);

export interface Site {
  id: string;
  name: string;
  protocol: Protocol;
  host: string;
  port: number;
  user: string;
  keyFile: string | null;
  remoteDir: string | null;
  localDir: string | null;
  /** Carpeta de la lista en la que aparece. */
  group: string | null;
  color: string | null;
  readOnly: boolean;
  /** Conecta sin pasar por el proxy. */
  direct: boolean;
  /** Está en la lista común de la red. */
  shared: boolean;
  hasPassword: boolean;
}

/** Carpetas favoritas de un sitio. */
export interface Favorites {
  local: string[];
  remote: string[];
}

export interface Imported {
  added: number;
  repeated: number;
  withoutPassword: string[];
  unknown: string[];
}

export interface Settings {
  /** Archivos que se copian a la vez en cada conexión. */
  connections: number;
  /** En KB por segundo. Cero es sin límite. */
  uploadLimit: number;
  downloadLimit: number;
  notifyFinished: boolean;
  /** Hace las sincronizaciones programadas también con el programa cerrado. */
  background: boolean;
  sharedDir: string | null;
  proxy: Proxy | null;
}

export interface Proxy {
  kind: "socks5" | "http";
  host: string;
  port: number;
  user: string;
  hasPassword: boolean;
}

export interface Hit {
  dir: string;
  entry: Entry;
}

export interface Found {
  task: number;
  hits: Hit[];
  visited: number;
  current: string;
}

export interface SearchEnd {
  visited: number;
  full: boolean;
  problems: string[];
}

export interface Size {
  files: number;
  dirs: number;
  bytes: number;
  /** Carpetas que no se han podido leer. */
  unread: number;
}

export type Preview =
  | { kind: "image"; url: string }
  | { kind: "text"; text: string; cut: boolean }
  | { kind: "unknown" };

export interface Access {
  owner: string | null;
  rules: { who: string; allow: boolean; rights: string; inherited: boolean }[];
}

export interface FileType {
  icon: string | null;
  label: string | null;
}

export type When =
  | { kind: "every"; minutes: number }
  /** `days`: 1 es lunes y 7, domingo. */
  | { kind: "daily"; time: string; days: number[] };

export interface Task {
  id: string;
  name: string;
  site: string;
  localDir: string;
  remoteDir: string;
  mode: SyncMode;
  deleteExtra: boolean;
  when: When;
  enabled: boolean;
  last?: { time: number; ok: boolean; text: string } | null;
  next?: number | null;
  running?: boolean;
}

export interface Schedule {
  tasks: Task[];
  /** Se hacen también con el programa cerrado. */
  background: boolean;
  /** Por qué Windows no las va a hacer con el programa cerrado. */
  problem: string | null;
  /** Las está haciendo otra copia del programa. */
  elsewhere: boolean;
}

export interface About {
  version: string;
  dataDir: string;
}

export interface Folder {
  name: string;
  path: string;
  expandable: boolean;
  kind: "folder" | "desktop" | "downloads" | "documents" | "pictures" | "music" | "videos" | "drive" | "server";
}

export interface Report {
  done: number;
  problems: string[];
}

export type Scope = "selected" | "all" | "files" | "dirs";

export interface Edit {
  id: number;
  tab: number;
  host: string;
  name: string;
  dir: string;
  changed: boolean;
  uploading: boolean;
}

export type SyncMode = "upload" | "download" | "both";

export interface SyncItem {
  path: string;
  action: "upload" | "download" | "deleteLocal" | "deleteRemote";
  reason: "missing" | "newer" | "size" | "targetNewer" | "extra";
  isDir: boolean;
  size: number;
}

export interface Comparison {
  items: SyncItem[];
  same: number;
  ignored: string[];
}

export interface TransferRequest {
  direction: Direction;
  sourceDir: string;
  names: string[];
  targetDir: string;
}

export const api = {
  connect: (tab: number, params: ConnectParams, accept: string | null) =>
    invoke<Listing>("connect", { tab, params, accept }),
  /** Devuelve `null` si hay que pedir la contraseña. */
  connectSite: (tab: number, id: string, password: string | null, accept: string | null) =>
    invoke<Listing | null>("connect_site", { tab, id, password, accept }),
  disconnect: (tab: number) => invoke<void>("disconnect", { tab }),

  listSites: () => invoke<Site[]>("list_sites"),
  /** `password`: `null` conserva la guardada y un texto vacío la borra. */
  saveSite: (site: Site, password: string | null) => invoke<Site>("save_site", { site, password }),
  /** Vuelve a leer la lista común. Devuelve el problema que haya. */
  refreshShared: () => invoke<string | null>("refresh_shared"),
  getFavorites: (site: string) => invoke<Favorites>("get_favorites", { site }),
  setFavorites: (site: string, folders: Favorites) => invoke<void>("set_favorites", { site, folders }),
  deleteSite: (id: string) => invoke<void>("delete_site", { id }),

  filezillaFile: () => invoke<string | null>("filezilla_file"),
  /** Devuelve `null` si el archivo está cifrado y falta la clave. */
  importSites: (path: string, key: string | null) =>
    invoke<Imported | null>("import_sites", { path, key }),
  /** Con `key` lleva también las contraseñas, y todo cifrado. */
  exportSites: (path: string, key: string | null) => invoke<number>("export_sites", { path, key }),

  getSettings: () => invoke<Settings>("get_settings"),
  /** `proxyPassword`: `null` conserva la guardada y un texto vacío la borra. */
  saveSettings: (settings: Settings, proxyPassword: string | null) =>
    invoke<Settings>("save_settings", { settings, proxyPassword }),
  installUpdate: () => invoke<void>("install_update"),
  restart: () => invoke<void>("restart"),
  about: () => invoke<About>("about"),
  openDataDir: () => invoke<void>("open_data_dir"),
  openWebsite: () => invoke<void>("open_website"),
  openDownloads: () => invoke<void>("open_downloads"),

  listRemote: (tab: number, path: string) => invoke<Listing>("list_remote", { tab, path }),
  makeRemoteDir: (tab: number, dir: string, name: string) =>
    invoke<void>("make_remote_dir", { tab, dir, name }),
  renameRemote: (tab: number, dir: string, from: string, to: string) =>
    invoke<void>("rename_remote", { tab, dir, from, to }),
  deleteRemote: (tab: number, dir: string, names: string[]) =>
    invoke<Report>("delete_remote", { tab, dir, names }),
  changePermissions: (tab: number, dir: string, names: string[], mode: number, scope: Scope) =>
    invoke<Report>("change_permissions", { tab, dir, names, mode, scope }),

  localStart: () => invoke<{ drives: string[]; path: string }>("local_start"),
  localPlaces: () => invoke<Folder[]>("local_places"),
  localFolders: (path: string) => invoke<Folder[]>("local_folders", { path }),
  listLocal: (path: string, parent = false) => invoke<Listing>("list_local", { path, parent }),
  makeLocalDir: (dir: string, name: string) => invoke<void>("make_local_dir", { dir, name }),
  renameLocal: (dir: string, from: string, to: string) =>
    invoke<void>("rename_local", { dir, from, to }),
  deleteLocal: (dir: string, names: string[]) => invoke<void>("delete_local", { dir, names }),
  splitPaths: (paths: string[]) => invoke<[string, string][]>("split_paths", { paths }),

  localPermissions: (dir: string, names: string[]) =>
    invoke<(string | null)[]>("local_permissions", { dir, names }),
  localAccess: (dir: string, name: string) => invoke<Access>("local_access", { dir, name }),
  /** `null` pide el de las carpetas. */
  fileTypes: (extensions: (string | null)[]) => invoke<FileType[]>("file_types", { extensions }),
  compress: (dir: string, names: string[], name: string) =>
    invoke<string>("compress_files", { dir, names, name }),
  extract: (dir: string, name: string) => invoke<string>("extract_file", { dir, name }),
  /** Carpeta del Explorador sobre la que se acaba de soltar algo. */
  dropFolder: () => invoke<string | null>("drop_folder"),

  search: (task: number, tab: number, side: Side, dir: string, text: string) =>
    invoke<SearchEnd>("search_files", { task, tab, side, dir, text }),
  measure: (task: number, tab: number, side: Side, dir: string, names: string[]) =>
    invoke<Size>("measure_files", { task, tab, side, dir, names }),
  cancelTask: (task: number) => invoke<void>("cancel_task", { task }),
  preview: (tab: number, side: Side, dir: string, name: string) =>
    invoke<Preview>("preview_file", { tab, side, dir, name }),

  listHistory: () => invoke<HistoryRecord[]>("list_history"),
  clearHistory: () => invoke<void>("clear_history"),
  exportHistory: (path: string) => invoke<number>("export_history", { path }),

  listSchedule: () => invoke<Schedule>("list_schedule"),
  saveSchedule: (task: Task) => invoke<void>("save_schedule", { task }),
  deleteSchedule: (id: string) => invoke<void>("delete_schedule", { id }),
  setBackground: (on: boolean) => invoke<void>("set_background", { on }),
  runSchedule: (id: string) => invoke<void>("run_schedule", { id }),

  prepare: (tab: number, request: TransferRequest) =>
    invoke<Prepared>("prepare_transfer", { tab, request }),
  start: (id: number, onConflict: OnConflict) => invoke<void>("start_transfer", { id, onConflict }),
  listTransfers: () => invoke<Job[]>("list_transfers"),
  pause: (id: number) => invoke<void>("pause_transfer", { id }),
  resume: (tab: number, id: number) => invoke<void>("resume_transfer", { tab, id }),
  cancel: (tab: number, id: number) => invoke<void>("cancel_transfer", { tab, id }),
  remove: (id: number) => invoke<void>("remove_transfer", { id }),

  edit: (tab: number, dir: string, name: string, editor: string | null) =>
    invoke<void>("edit_remote", { tab, dir, name, editor }),
  listEdits: () => invoke<Edit[]>("list_edits"),
  uploadEdit: (id: number, force: boolean) => invoke<"done" | "conflict">("upload_edit", { id, force }),
  closeEdit: (id: number) => invoke<void>("close_edit", { id }),

  compare: (tab: number, mode: SyncMode, localDir: string, remoteDir: string) =>
    invoke<Comparison>("compare_folders", { tab, request: { mode, localDir, remoteDir } }),
  cancelCompare: (tab: number) => invoke<void>("cancel_compare", { tab }),
  applySync: (tab: number, chosen: number[]) => invoke<void>("apply_sync", { tab, chosen }),
};

let lastTask = 0;
/** Número para una búsqueda o una medida, con el que se puede cortar. */
export const newTask = () => ++lastTask;

export function asError(error: unknown): AppError {
  if (error && typeof error === "object" && "kind" in error) return error as AppError;
  return { kind: "other", message: String(error) };
}

export function errorText(error: unknown): string {
  const e = asError(error);
  if (e.kind === "cancelled") return "Cancelado.";
  if (e.kind === "cannotResume") return "No se puede reanudar el archivo.";
  if (e.kind === "untrusted") return `No se ha confirmado la identidad de ${e.host}.`;
  return e.message;
}
