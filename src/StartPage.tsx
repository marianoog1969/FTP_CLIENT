import { open } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useRef, useState, type CSSProperties, type FormEvent } from "react";
import { api, errorText, type ConnectParams, type Protocol, type Site } from "./api";
import { SITE_COLORS, siteColor } from "./colors";
import { ExportDialog } from "./ExportDialog";
import { Icon } from "./Icon";
import { idea } from "./ideas";
import { when } from "./format";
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
  group: null,
  color: null,
  readOnly: false,
  direct: false,
  shared: false,
  hasPassword: false,
};

/** Han cambiado los ajustes: puede haber otra lista común u otro proxy. */
export const SETTINGS_CHANGED = "ajustes-cambiados";
const LAST = "ultimo-sitio";
/** Carpetas de la lista que están plegadas. */
const FOLDED = "carpetas-plegadas";
const collator = new Intl.Collator("es", { numeric: true, sensitivity: "base" });

/** Primero los que no están en ninguna carpeta y después, cada carpeta por orden. */
function grouped(sites: Site[]): { name: string | null; sites: Site[] }[] {
  const names = [...new Set(sites.flatMap((s) => s.group ?? []))].sort(collator.compare);
  return [null, ...names]
    .map((name) => ({ name, sites: sites.filter((s) => s.group === name) }))
    .filter((g) => g.sites.length > 0);
}

function readFolded(): string[] {
  try {
    return JSON.parse(localStorage.getItem(FOLDED) ?? "[]") as string[];
  } catch {
    return [];
  }
}

/** Últimos sitios usados, con la hora, del más reciente al más antiguo. */
const RECENT = "sitios-recientes";
const MAX_RECENT = 4;
type Recent = { id: string; time: number };
function readRecent(): Recent[] {
  try {
    return JSON.parse(localStorage.getItem(RECENT) ?? "[]") as Recent[];
  } catch {
    return [];
  }
}
export function addRecent(id: string) {
  const rest = readRecent().filter((r) => r.id !== id);
  localStorage.setItem(RECENT, JSON.stringify([{ id, time: Date.now() }, ...rest].slice(0, MAX_RECENT)));
}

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
  const [exporting, setExporting] = useState(false);
  const [folded, setFolded] = useState(readFolded);
  // Por qué no se ha podido leer la lista común, y qué ajustes hay para lo que solo a veces se enseña.
  const [sharedProblem, setSharedProblem] = useState<string | null>(null);
  const [options, setOptions] = useState({ shared: false, proxy: false });
  const [exported, setExported] = useState<string | null>(null);
  const form = useRef<HTMLFormElement>(null);
  const isNew = site.id === "";
  // La ficha solo sale al editar o al crear uno.
  const [editing, setEditing] = useState(!idea(37));

  const pick = (next: Site) => {
    setSite(next);
    setPassword(null);
    setDirty(false);
    setRemoving(false);
    setProblem(null);
  };

  // Al volver a la pestaña puede haber sitios nuevos, guardados desde otra.
  const first = useRef(true);
  const refresh = useCallback(async () => {
    const show = async () => {
      const all = await api.listSites();
      setSites(all);
      if (!first.current) return;
      first.current = false;
      const last = all.find((s) => s.id === localStorage.getItem(LAST)) ?? all[0];
      if (last) pick(last);
    };
    await show();
    const { sharedDir, proxy } = await api.getSettings();
    setOptions({ shared: sharedDir !== null, proxy: proxy !== null });
    // La carpeta de red puede tardar: mientras, ya se ve la copia de este equipo.
    setSharedProblem(sharedDir === null ? null : await api.refreshShared().catch(errorText));
    if (sharedDir !== null) await show();
  }, []);
  useEffect(() => {
    if (!visible) return;
    void refresh();
    const changed = () => void refresh();
    window.addEventListener(SETTINGS_CHANGED, changed);
    return () => window.removeEventListener(SETTINGS_CHANGED, changed);
  }, [visible, refresh]);

  const fold = (name: string) => {
    const next = folded.includes(name) ? folded.filter((n) => n !== name) : [...folded, name];
    setFolded(next);
    localStorage.setItem(FOLDED, JSON.stringify(next));
  };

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
    return { ...site, host, user: site.user.trim(), name: site.name.trim() || host, group: site.group?.trim() || null };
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
    addRecent(target.id);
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

  const usesKey = site.protocol === "sftp" && site.keyFile !== null;
  const wanted = search.trim().toLowerCase();
  const shown = (sites ?? []).filter((s) =>
    `${s.name} ${s.host} ${s.user} ${s.group ?? ""}`.toLowerCase().includes(wanted),
  );
  const message = problem ?? error;

  const importDialogs = (
    <>
      {exporting && <ExportDialog onExported={setExported} onClose={() => setExporting(false)} />}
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
    </>
  );

  if (!editing && ready && sites.length > 0) {
    const recent = readRecent().flatMap(({ id, time }) => {
      const found = sites.find((s) => s.id === id);
      return found ? [{ site: found, time }] : [];
    });
    const card = (s: Site, time?: number) => (
      <div
        key={s.id}
        className={`site-card${s.color ? " colored" : ""}${time ? " recent" : ""}`}
        style={{ "--site": siteColor(s.color) } as CSSProperties}
      >
        <button
          type="button"
          className="open"
          title="Doble clic para conectar"
          disabled={connecting}
          onDoubleClick={() => enter(s)}
          onKeyDown={(e) => e.key === "Enter" && enter(s)}
        >
          <Icon name={s.protocol === "ftp" ? "unlock" : "server"} />
          <strong>{s.name}</strong>
          <span>
            {s.user}@{s.host}
          </span>
          {time && <small>{when(time)}</small>}
        </button>
        <button
          type="button"
          className="tool"
          title="Editar los datos del sitio"
          aria-label={`Editar ${s.name}`}
          onClick={() => {
            pick(s);
            setEditing(true);
          }}
        >
          <Icon name="edit" />
        </button>
      </div>
    );
    return (
      <main className="start sites-only">
        <header>
          <h1>Sitios</h1>
          <input
            type="search"
            aria-label="Buscar un sitio"
            placeholder="Buscar un sitio"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          <span className="gap" />
          <button type="button" className="quiet" onClick={() => setImporting(true)}>
            Importar…
          </button>
          <button type="button" className="quiet" onClick={() => setExporting(true)}>
            Exportar…
          </button>
          <button
            type="button"
            className="primary"
            onClick={() => {
              pick(NEW);
              setEditing(true);
            }}
          >
            <Icon name="add" />
            Nuevo sitio
          </button>
        </header>
        {(message || connecting) && (
          <p className={`notice${message ? " error" : " bar"}`} role="status">
            {connecting ? "Conectando…" : message}
          </p>
        )}
        {wanted === "" && recent.length > 0 && (
          <section>
            <h2>Usados hace poco</h2>
            <div className="site-cards">{recent.map(({ site, time }) => card(site, time))}</div>
          </section>
        )}
        {grouped(shown).map(({ name, sites }) => (
          <section key={name ?? ""}>
            <h2>{name ?? "Sin carpeta"}</h2>
            <div className="site-cards">{sites.map((s) => card(s))}</div>
          </section>
        ))}
        {shown.length === 0 && <p className="hint">Ningún sitio coincide con la búsqueda.</p>}
        {importDialogs}
      </main>
    );
  }

  return (
    <main className="start">
      <aside className="site-list">
        {idea(37) && (sites?.length ?? 0) > 0 && (
          <button type="button" className="quiet" onClick={() => setEditing(false)}>
            ← Volver a los sitios
          </button>
        )}
        <div className="site-list-head">
          <h1>Sitios</h1>
          <button type="button" onClick={() => pick(NEW)}>
            <Icon name="add" />
            Nuevo
          </button>
        </div>
        {(sites?.length ?? 0) > 0 && (
          <input
            type="search"
            aria-label="Buscar un sitio"
            placeholder="Buscar un sitio"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        )}
        <div role="listbox" aria-label="Sitios guardados">
          {grouped(shown).map(({ name, sites }) => {
            // Al buscar se ve todo lo que coincide, aunque su carpeta esté plegada.
            const open = name === null || wanted !== "" || !folded.includes(name);
            return (
              <div key={name ?? ""} role="group" aria-label={name ?? undefined}>
                {name !== null && (
                  <button
                    type="button"
                    className={`site-group${open ? " open" : ""}`}
                    aria-expanded={open}
                    onClick={() => fold(name)}
                  >
                    <Icon name="chevron" />
                    <span>{name}</span>
                    <span>{sites.length}</span>
                  </button>
                )}
                {open &&
                  sites.map((s) => (
                    <button
                      key={s.id}
                      type="button"
                      role="option"
                      aria-selected={s.id === site.id}
                      style={{ "--site": siteColor(s.color) } as CSSProperties}
                      className={s.color ? "colored" : undefined}
                      onClick={() => s.id !== site.id && pick(s)}
                      onDoubleClick={() => !connecting && enter(s)}
                    >
                      <Icon name={s.protocol === "ftp" ? "unlock" : "server"} />
                      <strong>{s.name}</strong>
                      {s.shared && (
                        <em title="Está en la lista común">
                          <Icon name="shared" />
                        </em>
                      )}
                      <span>
                        {s.user}@{s.host}
                      </span>
                    </button>
                  ))}
              </div>
            );
          })}
          {ready && shown.length === 0 && (
            <p className="hint">
              {wanted
                ? "Ningún sitio coincide con la búsqueda."
                : "Guarda aquí los servidores que uses. La próxima vez conectarás con un doble clic."}
            </p>
          )}
        </div>
        {sharedProblem && (
          <p className="notice warn" role="status">
            {sharedProblem}
          </p>
        )}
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
            onClick={() => setExporting(true)}
          >
            Exportar…
          </button>
        </div>
      </aside>

      <form ref={form} className="site-form" onSubmit={(e) => void submit(e)}>
        <h2>{isNew ? "Nuevo sitio" : site.name || "Sin nombre"}</h2>

        <fieldset disabled={connecting}>
          <div className="fields">
            <label className="grow">
              Nombre
              <input
                placeholder={site.host || "Por ejemplo, Web de la empresa"}
                value={site.name}
                onChange={(e) => set({ name: e.target.value })}
              />
            </label>
            <label className="group">
              Carpeta (opcional)
              <input
                list="carpetas"
                placeholder="Ninguna"
                value={site.group ?? ""}
                onChange={(e) => set({ group: e.target.value || null })}
              />
              <datalist id="carpetas">
                {[...new Set((sites ?? []).flatMap((s) => s.group ?? []))].map((name) => (
                  <option key={name} value={name} />
                ))}
              </datalist>
            </label>
          </div>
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
          <h3>Color y opciones</h3>
          <div className="swatches" role="radiogroup" aria-label="Color del sitio">
            {[{ key: null, label: "Sin color" }, ...SITE_COLORS].map(({ key, label }) => (
              <button
                key={label}
                type="button"
                role="radio"
                title={label}
                aria-label={label}
                aria-checked={site.color === key}
                style={{ "--site": siteColor(key) } as CSSProperties}
                onClick={() => set({ color: key })}
              />
            ))}
          </div>
          <label className="check">
            <input
              type="checkbox"
              checked={site.readOnly}
              onChange={(e) => set({ readOnly: e.target.checked })}
            />
            Solo lectura: no deja subir, borrar ni cambiar nada en el servidor
          </label>
          {(options.proxy || site.direct) && (
            <label className="check">
              <input
                type="checkbox"
                checked={site.direct}
                onChange={(e) => set({ direct: e.target.checked })}
              />
              Conectar sin pasar por el proxy
            </label>
          )}
          {(options.shared || site.shared) && (
            <label className="check">
              <input
                type="checkbox"
                checked={site.shared}
                onChange={(e) => set({ shared: e.target.checked })}
              />
              En la lista común, sin la contraseña
            </label>
          )}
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

      {importDialogs}
    </main>
  );
}
