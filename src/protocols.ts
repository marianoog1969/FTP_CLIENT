import type { Protocol } from "./api";

export const PROTOCOLS: Record<Protocol, { label: string; port: number }> = {
  sftp: { label: "SFTP", port: 22 },
  ftps: { label: "FTPS", port: 21 },
  ftpsImplicit: { label: "FTPS implícito", port: 990 },
  ftp: { label: "FTP sin cifrar", port: 21 },
};

/** Servidor con el que está conectada una pestaña. */
export interface Server {
  protocol: Protocol;
  host: string;
  user: string;
  /** Nombre del sitio guardado, si se ha conectado desde uno. */
  site: string | null;
  siteId: string | null;
  color: string | null;
  readOnly: boolean;
}
