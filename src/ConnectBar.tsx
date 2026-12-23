import { open } from "@tauri-apps/plugin-dialog";
import { useState, type FormEvent } from "react";
import type { ConnectParams, Protocol } from "./api";
import { Icon } from "./Icon";

export const PROTOCOLS: Record<Protocol, { label: string; port: number }> = {
  sftp: { label: "SFTP", port: 22 },
  ftps: { label: "FTPS", port: 21 },
  ftpsImplicit: { label: "FTPS implícito", port: 990 },
  ftp: { label: "FTP sin cifrar", port: 21 },
};

interface Remembered {
  protocol: Protocol;
  host: string;
  port: string;
  user: string;
  keyFile: string;
}

const STORAGE = "ultima-conexion";

function remembered(): Remembered {
  const empty: Remembered = { protocol: "sftp", host: "", port: "22", user: "", keyFile: "" };
  try {
    const saved = { ...empty, ...JSON.parse(localStorage.getItem(STORAGE) ?? "{}") };
    return saved.protocol in PROTOCOLS ? saved : empty;
  } catch {
    return empty;
  }
}

export interface Server {
  protocol: Protocol;
  host: string;
  user: string;
  /** Nombre del sitio guardado, si se ha conectado desde uno. */
  site: string | null;
}

interface Props {
  server: Server | null;
  connecting: boolean;
  error: string | null;
  onConnect: (params: ConnectParams) => void;
  onDisconnect: () => void;
  onSites: () => void;
  onSaveSite: (params: ConnectParams) => void;
  onSync: () => void;
}

export function ConnectBar(props: Props) {
  const { server, connecting, error } = props;
  const [form, setForm] = useState(remembered);
  const [password, setPassword] = useState("");
  const set = (patch: Partial<Remembered>) => setForm((f) => ({ ...f, ...patch }));

  if (server) {
    const secure = server.protocol !== "ftp";
    return (
      <header className="connect connected">
        <span className={secure ? "safety" : "safety unsafe"}>
          <Icon name={secure ? "lock" : "unlock"} />
          {PROTOCOLS[server.protocol].label}
        </span>
        <strong>
          {server.site && `${server.site}, `}
          {server.user}@{server.host}
        </strong>
        <button type="button" onClick={props.onSync}>
          Sincronizar carpetas…
        </button>
        <button type="button" onClick={props.onSites}>
          Sitios…
        </button>
        <button type="button" onClick={props.onDisconnect}>
          Desconectar
        </button>
      </header>
    );
  }

  const read = (): ConnectParams => {
    // Se admite pegar direcciones como sftp://servidor/.
    const host = form.host.trim().replace(/^[a-z]+:\/\//i, "").replace(/\/.*$/, "");
    const next = { ...form, host, user: form.user.trim() };
    setForm(next);
    localStorage.setItem(STORAGE, JSON.stringify(next));
    return {
      protocol: next.protocol,
      host,
      port: Number(next.port),
      user: next.user,
      password,
      keyFile: next.protocol === "sftp" && next.keyFile ? next.keyFile : null,
    };
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    props.onConnect(read());
  };

  const pickKey = async () => {
    const path = await open({ title: "Elige la clave privada", multiple: false, directory: false });
    if (path) set({ keyFile: path });
  };

  const usesKey = form.protocol === "sftp" && form.keyFile !== "";

  return (
    <header>
      <form className="connect" onSubmit={submit}>
        <button type="button" onClick={props.onSites}>
          Sitios…
        </button>
        <label>
          Protocolo
          <select
            value={form.protocol}
            onChange={(e) => {
              const protocol = e.target.value as Protocol;
              set({ protocol, port: String(PROTOCOLS[protocol].port) });
            }}
          >
            {Object.entries(PROTOCOLS).map(([value, { label }]) => (
              <option key={value} value={value}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <label className="grow">
          Servidor
          <input
            required
            autoFocus
            spellCheck={false}
            placeholder="ftp.ejemplo.es"
            value={form.host}
            onChange={(e) => set({ host: e.target.value })}
          />
        </label>
        <label className="port">
          Puerto
          <input
            required
            type="number"
            min={1}
            max={65535}
            value={form.port}
            onChange={(e) => set({ port: e.target.value })}
          />
        </label>
        <label className="grow">
          Usuario
          <input
            required
            spellCheck={false}
            autoComplete="off"
            value={form.user}
            onChange={(e) => set({ user: e.target.value })}
          />
        </label>
        <label className="grow">
          {usesKey ? "Frase de paso de la clave" : "Contraseña"}
          <input
            type="password"
            autoComplete="off"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </label>
        {form.protocol === "sftp" &&
          (usesKey ? (
            <button type="button" title={form.keyFile} onClick={() => set({ keyFile: "" })}>
              Quitar clave
            </button>
          ) : (
            <button type="button" onClick={() => void pickKey()}>
              Usar clave…
            </button>
          ))}
        <button type="button" disabled={form.host.trim() === ""} onClick={() => props.onSaveSite(read())}>
          Guardar sitio…
        </button>
        <button type="submit" className="primary" disabled={connecting}>
          {connecting ? "Conectando…" : "Conectar"}
        </button>
      </form>
      {form.protocol === "ftp" && (
        <p className="notice warn">
          Con FTP sin cifrar, la contraseña y los archivos viajan a la vista. Usa SFTP o FTPS si el
          servidor lo admite.
        </p>
      )}
      {error && (
        <p className="notice error" role="alert">
          {error}
        </p>
      )}
    </header>
  );
}
