import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useState, type FormEvent } from "react";
import { api, errorText, type ConnectParams, type Protocol, type Site } from "./api";
import { PROTOCOLS } from "./ConnectBar";
import { Modal } from "./Dialogs";

const NEW: Site = {
  id: "",
  name: "",
  protocol: "sftp",
  host: "",
  port: 22,
  user: "",
  keyFile: null,
  remoteDir: null,
  localDir: null,
  hasPassword: false,
};

interface Props {
  /** Datos escritos en la barra de conexión, para guardarlos como un sitio nuevo. */
  draft: ConnectParams | null;
  /** Carpetas abiertas ahora, para rellenar las iniciales. */
  folders: { local: string; remote: string };
  onConnect: (site: Site) => void;
  onClose: () => void;
}

export function SiteManager({ draft, folders, onConnect, onClose }: Props) {
  const [sites, setSites] = useState<Site[]>([]);
  const [site, setSite] = useState<Site>(
    draft ? { ...NEW, ...draft, name: draft.host, hasPassword: false } : NEW,
  );
  // `null` deja la contraseña como esté.
  const [password, setPassword] = useState<string | null>(draft?.password || null);
  const [dirty, setDirty] = useState(draft !== null);
  const [removing, setRemoving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void api.listSites().then((all) => {
      setSites(all);
      if (!draft && all[0]) setSite(all[0]);
    });
  }, [draft]);

  const pick = (next: Site) => {
    setSite(next);
    setPassword(null);
    setDirty(false);
    setRemoving(false);
    setError(null);
  };
  const set = (patch: Partial<Site>) => {
    setSite((s) => ({ ...s, ...patch }));
    setDirty(true);
  };

  const save = async (): Promise<Site | null> => {
    try {
      const saved = await api.saveSite(
        { ...site, host: site.host.trim(), user: site.user.trim() },
        password,
      );
      setSites(await api.listSites());
      pick(saved);
      return saved;
    } catch (e) {
      setError(errorText(e));
      return null;
    }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const saved = dirty ? await save() : site;
    if (saved) onConnect(saved);
  };

  const remove = async () => {
    try {
      await api.deleteSite(site.id);
      const all = await api.listSites();
      setSites(all);
      pick(all[0] ?? NEW);
    } catch (e) {
      setError(errorText(e));
    }
  };

  const pickKey = async () => {
    const path = await open({ title: "Elige la clave privada", multiple: false, directory: false });
    if (path) set({ keyFile: path });
  };
  const pickFolder = async () => {
    const path = await open({ title: "Elige la carpeta de este equipo", multiple: false, directory: true });
    if (path) set({ localDir: path });
  };

  const usesKey = site.protocol === "sftp" && site.keyFile !== null;

  return (
    <Modal title="Sitios" wide onClose={onClose}>
      <div className="sites">
        <div className="site-list">
          <div role="listbox" aria-label="Sitios guardados">
            {sites.map((s) => (
              <button
                key={s.id}
                type="button"
                role="option"
                aria-selected={s.id === site.id}
                onClick={() => pick(s)}
                onDoubleClick={() => onConnect(s)}
              >
                <strong>{s.name}</strong>
                <span>{s.host}</span>
              </button>
            ))}
            {sites.length === 0 && <p className="hint">Todavía no hay sitios guardados.</p>}
          </div>
          <button type="button" onClick={() => pick(NEW)}>
            Nuevo sitio
          </button>
        </div>

        <form onSubmit={(e) => void submit(e)}>
          <label>
            Nombre
            <input required value={site.name} onChange={(e) => set({ name: e.target.value })} />
          </label>
          <div className="fields">
            <label>
              Protocolo
              <select
                value={site.protocol}
                onChange={(e) => {
                  const protocol = e.target.value as Protocol;
                  set({ protocol, port: PROTOCOLS[protocol].port });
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
                spellCheck={false}
                value={site.host}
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
                value={site.port || ""}
                onChange={(e) => set({ port: Number(e.target.value) })}
              />
            </label>
          </div>
          <div className="fields">
            <label className="grow">
              Usuario
              <input
                required
                spellCheck={false}
                autoComplete="off"
                value={site.user}
                onChange={(e) => set({ user: e.target.value })}
              />
            </label>
            <label className="grow">
              {usesKey ? "Frase de paso de la clave" : "Contraseña"}
              <input
                type="password"
                autoComplete="off"
                placeholder={site.hasPassword ? "Guardada en Windows" : "Se pedirá al conectar"}
                value={password ?? ""}
                onChange={(e) => {
                  setPassword(e.target.value || (site.hasPassword ? null : ""));
                  setDirty(true);
                }}
              />
            </label>
            {site.hasPassword && (
              <button
                type="button"
                onClick={() => {
                  setPassword("");
                  set({ hasPassword: false });
                }}
              >
                Olvidarla
              </button>
            )}
          </div>
          {site.protocol === "sftp" && (
            <div className="fields">
              <label className="grow">
                Clave privada (opcional)
                <input
                  spellCheck={false}
                  value={site.keyFile ?? ""}
                  onChange={(e) => set({ keyFile: e.target.value || null })}
                />
              </label>
              <button type="button" onClick={() => void pickKey()}>
                Elegir…
              </button>
            </div>
          )}
          <div className="fields">
            <label className="grow">
              Carpeta inicial del servidor (opcional)
              <input
                spellCheck={false}
                placeholder={folders.remote || "/"}
                value={site.remoteDir ?? ""}
                onChange={(e) => set({ remoteDir: e.target.value || null })}
              />
            </label>
            {folders.remote && (
              <button type="button" onClick={() => set({ remoteDir: folders.remote })}>
                Usar la actual
              </button>
            )}
          </div>
          <div className="fields">
            <label className="grow">
              Carpeta inicial de este equipo (opcional)
              <input
                spellCheck={false}
                placeholder={folders.local}
                value={site.localDir ?? ""}
                onChange={(e) => set({ localDir: e.target.value || null })}
              />
            </label>
            <button type="button" onClick={() => void pickFolder()}>
              Elegir…
            </button>
          </div>
          {error && (
            <p className="notice error" role="alert">
              {error}
            </p>
          )}
          <div className="actions">
            {site.id !== "" &&
              (removing ? (
                <button type="button" className="danger first" onClick={() => void remove()}>
                  Borrar el sitio y su contraseña
                </button>
              ) : (
                <button type="button" className="first" onClick={() => setRemoving(true)}>
                  Borrar…
                </button>
              ))}
            <button type="button" onClick={onClose}>
              Cerrar
            </button>
            <button
              type="button"
              disabled={!dirty}
              onClick={(e) => {
                if (e.currentTarget.form!.reportValidity()) void save();
              }}
            >
              Guardar
            </button>
            <button type="submit" className="primary">
              Conectar
            </button>
          </div>
        </form>
      </div>
    </Modal>
  );
}
