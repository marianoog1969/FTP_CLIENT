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

export interface Listing {
  path: string;
  entries: Entry[];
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
  hasPassword: boolean;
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
}

export interface About {
  version: string;
  dataDir: string;
}

export interface Folder {
  name: string;
  path: string;
  expandable: boolean;
  kind: "folder" | "desktop" | "downloads" | "documents" | "pictures" | "music" | "videos" | "drive";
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
  deleteSite: (id: string) => invoke<void>("delete_site", { id }),

  filezillaFile: () => invoke<string | null>("filezilla_file"),
  importSites: (path: string) => invoke<Imported>("import_sites", { path }),
  exportSites: (path: string) => invoke<number>("export_sites", { path }),

  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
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
