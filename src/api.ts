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
  | { kind: "cancelled" };

export interface Prepared {
  id: number;
  files: number;
  bytes: number;
  conflicts: string[];
}

export interface TransferProgress {
  id: number;
  current: string;
  filesDone: number;
  filesTotal: number;
  bytesDone: number;
  bytesTotal: number;
}

export interface Outcome {
  copied: number;
  skipped: number;
  cancelled: boolean;
  problems: string[];
}

export interface TransferRequest {
  direction: Direction;
  sourceDir: string;
  names: string[];
  targetDir: string;
}

export const api = {
  connect: (params: ConnectParams, accept: string | null) =>
    invoke<Listing>("connect", { params, accept }),
  disconnect: () => invoke<void>("disconnect"),
  listRemote: (path: string) => invoke<Listing>("list_remote", { path }),
  listLocal: (path: string, parent = false) => invoke<Listing>("list_local", { path, parent }),
  localStart: () => invoke<{ drives: string[]; path: string }>("local_start"),
  makeRemoteDir: (dir: string, name: string) => invoke<void>("make_remote_dir", { dir, name }),
  makeLocalDir: (dir: string, name: string) => invoke<void>("make_local_dir", { dir, name }),
  splitPaths: (paths: string[]) => invoke<[string, string][]>("split_paths", { paths }),
  prepare: (request: TransferRequest) => invoke<Prepared>("prepare_transfer", { request }),
  run: (id: number, onConflict: OnConflict) => invoke<Outcome>("run_transfer", { id, onConflict }),
  cancel: (id: number) => invoke<void>("cancel_transfer", { id }),
};

export function asError(error: unknown): AppError {
  if (error && typeof error === "object" && "kind" in error) return error as AppError;
  return { kind: "other", message: String(error) };
}

export function errorText(error: unknown): string {
  const e = asError(error);
  if (e.kind === "cancelled") return "Cancelado.";
  if (e.kind === "untrusted") return `No se ha confirmado la identidad de ${e.host}.`;
  return e.message;
}
