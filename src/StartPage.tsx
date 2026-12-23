import { open, save as saveFile } from "@tauri-apps/plugin-dialog";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { api, errorText, type ConnectParams, type Protocol, type Site } from "./api";
import { count } from "./format";
import { Icon } from "./Icon";
import { ImportDialog } from "./ImportDialog";
import { PROTOCOLS } from "./protocols";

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

const LAST = "ultimo-sitio";
/** A partir de tantos sitios compensa un buscador. */
const SEARCHABLE = 8;

interface Props {
  visible: boolean;
  connecting: boolean;
  /** Por qué ha fallado el último intento de conectar. */
  error: string | null;
  onSite: (site: Site) => void;
  /** Conectar sin guardar el sitio. */
  onConnect: (params: ConnectParams) => void;
}

/** Gestor de sitios. Es lo primero que se ve al abrir el programa y en cada pestaña nueva. */
export function StartPage({ visible, connecting, error, onSite, onConnect }: Props) {
  const [sites, setSites] = useState<Site[] | null>(null);
  const [site, setSite] = useState<Site>(NEW);
  // `null` deja la contraseña guardada como esté.
  const [password, setPassword] = useState<string | null>(null);
  const [dirty, setDirty] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [importing, setImporting] = useState(false);
  const [exported, setExported] = useState<string | null>(null);
  const form = useRef<HTMLFormElement>(null);
  const isNew = site.id === "";

  const pick = (next: Site) => {
    setSite(next);
    setPassword(null);
    setDirty(false);
    setRemoving(false);
    setProblem(null);
  };

  // Al volver a la pestaña puede haber sitios nuevos, guardados desde otra.
  const first = useRef(true);
  useEffect(() => {
    if (!visible) return;
    void api.listSites().then((all) => {
      setSites(all);
      if (!first.current) return;
      first.current = false;
      const last = all.find((s) => s.id === localStorage.getItem(LAST)) ?? all[0];
      if (last) pick(last);
    });
  }, [visible]);

  const ready = sites !== null;
  useEffect(() => {
    if (!ready) return;
    // En un sitio guardado basta con pulsar Intro; en uno nuevo se empieza por el servidor.
    const target = site.id === "" ? "[name=host]" : "[type=submit]";
    form.current?.querySelector<HTMLElement>(target)?.focus({ preventScroll: true });
  }, [ready, site.id]);

  const set = (patch: Partial<Site>) => {
    setSite((s) => ({ ...s, ...patch }));
    setDirty(true);
  };

  /** Lo escrito, ya limpio. Se admite pegar direcciones como sftp://servidor/. */
  const clean = (): Site => {
    const host = site.host
      .trim()
      .replace(/^[a-z]+:\/\//i, "")
      .replace(/\/.*$/, "");
    return { ...site, host, user: site.user.trim(), name: site.name.trim() || host };
  };

  const save = async (): Promise<Site | null> => {
    try {
      const saved = await api.saveSite(clean(), password);
      setSites(await api.listSites());
      pick(saved);
      return saved;
    } catch (e) {
      setProblem(errorText(e));
      return null;
    }
  };

  const enter = (target: Site) => {
    localStorage.setItem(LAST, target.id);
    onSite(target);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const target = dirty || isNew ? await save() : site;
    if (target) enter(target);
  };

  const connectOnce = () => {
    if (!form.current!.reportValidity()) return;
    const { protocol, host, port, user, keyFile } = clean();
    onConnect({
      protocol,
      host,
      port,
      user,
      password: password ?? "",
      keyFile: protocol === "sftp" ? keyFile : null,
    });
  };

  const remove = async () => {
    try {
      await api.deleteSite(site.id);
      const all = await api.listSites();
      setSites(all);
      pick(all[0] ?? NEW);
    } catch (e) {
      setProblem(errorText(e));
    }
  };

  const pickKey = async () => {
    const path = await open({ title: "Elige la clave privada", multiple: false, directory: false });
    if (path) set({ keyFile: path });
  };
  const pickFolder = async () => {
    const path = await open({
      title: "Elige la carpeta de este equipo",
      multiple: false,
      directory: true,
    });
    if (path) set({ localDir: path });
  };

  const exportAll = async () => {
    setExported(null);
    try {
      const path = await saveFile({
        title: "Exportar los sitios",
        defaultPath: "sitios-ftp.json",
        filters: [{ name: "Sitios", extensions: ["json"] }],
      });
      if (!path) return;
      const total = await api.exportSites(path);
      setExported(`${count(total, "sitio exportado", "sitios exportados")}, sin contraseñas.`);
    } catch (e) {
      setExported(errorText(e));
    }
  };

  const usesKey = site.protocol === "sftp" && site.keyFile !== null;
  const wanted = search.trim().toLowerCase();
  const shown = (sites ?? []).filter((s) =>
    `${s.name} ${s.host} ${s.user}`.toLowerCase().includes(wanted),
  );
  const message = problem ?? error;

  return (
    <main className="start">
      <aside className="site-list">
        <div className="site-list-head">
          <h1>Sitios</h1>
          <button type="button" onClick={() => pick(NEW)}>
            <Icon name="add" />
            Nuevo
          </button>
        </div>
        {(sites?.length ?? 0) >= SEARCHABLE && (
          <input
            type="search"
            aria-label="Buscar un sitio"
            placeholder="Buscar un sitio"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        )}
        <div role="listbox" aria-label="Sitios guardados">
          {shown.map((s) => (
            <button
              key={s.id}
              type="button"
              role="option"
              aria-selected={s.id === site.id}
              onClick={() => s.id !== site.id && pick(s)}
              onDoubleClick={() => !connecting && enter(s)}
            >
              <Icon name={s.protocol === "ftp" ? "unlock" : "server"} />
              <strong>{s.name}</strong>
              <span>
                {s.user}@{s.host}
              </span>
            </button>
          ))}
          {ready && shown.length === 0 && (
            <p className="hint">
              {wanted
                ? "Ningún sitio coincide con la búsqueda."
                : "Guarda aquí los servidores que uses. La próxima vez conectarás con un doble clic."}
            </p>
          )}
        </div>
        {exported && (
          <p className="hint" role="status">
            {exported}
          </p>
        )}
        <div className="site-list-foot">
          <button type="button" className="quiet" onClick={() => setImporting(true)}>
            Importar…
          </button>
          <button
            type="button"
            className="quiet"
            disabled={!sites?.length}
            onClick={() => void exportAll()}
          >
            Exportar…
          </button>
        </div>
      </aside>

      <form ref={form} className="site-form" onSubmit={(e) => void submit(e)}>
        <h2>{isNew ? "Nuevo sitio" : site.name || "Sin nombre"}</h2>

        <fieldset disabled={connecting}>
          <label>
            Nombre
            <input
              placeholder={site.host || "Por ejemplo, Web de la empresa"}
              value={site.name}
              onChange={(e) => set({ name: e.target.value })}
            />
          </label>
          <div className="fields">
            <label className="protocol">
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
                name="host"
                spellCheck={false}
                placeholder="ftp.ejemplo.es"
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
          {site.protocol === "ftp" && (
            <p className="notice warn">
              Con FTP sin cifrar, la contraseña y los archivos viajan a la vista. Usa SFTP o FTPS si
              el servidor lo admite.
            </p>
          )}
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
          <h3>Carpetas al conectar</h3>
          <label>
            En el servidor (opcional)
            <input
              spellCheck={false}
              placeholder="La que indique el servidor"
              value={site.remoteDir ?? ""}
              onChange={(e) => set({ remoteDir: e.target.value || null })}
            />
          </label>
          <div className="fields">
            <label className="grow">
              En este equipo (opcional)
              <input
                spellCheck={false}
                placeholder="La carpeta del usuario"
                value={site.localDir ?? ""}
                onChange={(e) => set({ localDir: e.target.value || null })}
              />
            </label>
            <button type="button" onClick={() => void pickFolder()}>
              Elegir…
            </button>
          </div>
        </fieldset>

        <footer>
          {message && (
            <p className="notice error" role="alert">
              {message}
            </p>
          )}
          <div className="actions">
            {!isNew &&
              (removing ? (
                <button type="button" className="danger first" onClick={() => void remove()}>
                  Borrar el sitio y su contraseña
                </button>
              ) : (
                <button type="button" className="quiet first" onClick={() => setRemoving(true)}>
                  Borrar…
                </button>
              ))}
            {isNew ? (
              <button type="button" disabled={connecting} onClick={connectOnce}>
                Conectar sin guardar
              </button>
            ) : (
              <button
                type="button"
                disabled={!dirty || connecting}
                onClick={() => form.current!.reportValidity() && void save()}
              >
                Guardar
              </button>
            )}
            <button type="submit" className="primary" disabled={connecting}>
              {connecting ? "Conectando…" : isNew || dirty ? "Guardar y conectar" : "Conectar"}
            </button>
          </div>
        </footer>
      </form>

      {importing && (
        <ImportDialog
          onImported={() => {
            void api.listSites().then((all) => {
              setSites(all);
              if (isNew && !dirty && all[0]) pick(all[0]);
            });
          }}
          onClose={() => setImporting(false)}
        />
      )}
    </main>
  );
}
