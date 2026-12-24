import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useState, type FormEvent } from "react";
import { api, errorText, type Proxy, type Settings } from "./api";
import { Modal } from "./Dialogs";
import { ACCENTS, setPrefs, usePrefs, ZOOMS, type Prefs } from "./prefs";

interface Props {
  notify: boolean;
  onNotify: (notify: boolean) => void;
  onSaved: () => void;
  onClose: () => void;
}

const SECTIONS = ["Aspecto", "Transferencias", "Avisos", "Proxy", "Lista común"] as const;
const PORTS: Record<Proxy["kind"], number> = { socks5: 1080, http: 8080 };

export function SettingsDialog({ notify, onNotify, onSaved, onClose }: Props) {
  const prefs = usePrefs();
  const [section, setSection] = useState<(typeof SECTIONS)[number]>("Aspecto");
  const [settings, setSettings] = useState<Settings | null>(null);
  // `null` deja la contraseña guardada como esté.
  const [proxyPassword, setProxyPassword] = useState<string | null>(null);
  const [updates, setUpdates] = useState(notify);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void api.getSettings().then(setSettings);
  }, []);

  const set = (patch: Partial<Settings>) => setSettings((s) => s && { ...s, ...patch });
  const setProxy = (patch: Partial<Proxy>) =>
    setSettings((s) => s && s.proxy && { ...s, proxy: { ...s.proxy, ...patch } });

  const save = async (event: FormEvent) => {
    event.preventDefault();
    try {
      await api.saveSettings(settings!, proxyPassword);
      onNotify(updates);
      onSaved();
      onClose();
    } catch (e) {
      setError(errorText(e));
    }
  };

  const pickShared = async () => {
    const path = await open({ title: "Elige la carpeta de red", multiple: false, directory: true });
    if (path) set({ sharedDir: path });
  };

  const limit = (key: "uploadLimit" | "downloadLimit", label: string) => (
    <label>
      {label}
      <span className="unit">
        <input
          type="number"
          min={1}
          max={10_000_000}
          placeholder="Sin límite"
          value={settings?.[key] || ""}
          onChange={(e) => set({ [key]: Number(e.target.value) })}
        />
        KB por segundo
      </span>
    </label>
  );

  const look = () => (
    <>
      <label>
        Tema
        <select
          value={prefs.theme}
          onChange={(e) => setPrefs({ theme: e.target.value as Prefs["theme"] })}
        >
          <option value="system">El de Windows</option>
          <option value="light">Claro</option>
          <option value="dark">Oscuro</option>
        </select>
      </label>
      <div className="field">
        Color principal
        <div className="accents" role="radiogroup" aria-label="Color principal">
          {ACCENTS.map(({ key, label }) => (
            <button
              key={key}
              type="button"
              role="radio"
              data-accent={key}
              aria-checked={prefs.accent === key}
              onClick={() => setPrefs({ accent: key })}
            >
              <i />
              {label}
            </button>
          ))}
        </div>
      </div>
      <label>
        Tamaño del texto
        <select value={prefs.zoom} onChange={(e) => setPrefs({ zoom: Number(e.target.value) })}>
          {ZOOMS.map((zoom) => (
            <option key={zoom} value={zoom}>
              {zoom} %
            </option>
          ))}
        </select>
      </label>
      <label>
        Separación entre archivos
        <select
          value={prefs.density}
          onChange={(e) => setPrefs({ density: e.target.value as Prefs["density"] })}
        >
          <option value="compact">Compacta</option>
          <option value="normal">Normal</option>
          <option value="roomy">Amplia</option>
        </select>
      </label>
      <label className="check">
        <input
          type="checkbox"
          checked={prefs.nativeIcons}
          onChange={(e) => setPrefs({ nativeIcons: e.target.checked })}
        />
        Usar los iconos de Windows
      </label>
      <p className="hint">
        El aspecto cambia al momento. Las columnas se eligen con el botón que hay al final de su
        cabecera.
      </p>
    </>
  );

  const body = (s: Settings) => {
    switch (section) {
      case "Aspecto":
        return look();
      case "Transferencias":
        return (
          <>
            <label>
              Archivos a la vez en cada conexión
              <select
                value={s.connections}
                onChange={(e) => set({ connections: Number(e.target.value) })}
              >
                {[1, 2, 3, 4, 5, 6, 7, 8].map((n) => (
                  <option key={n}>{n}</option>
                ))}
              </select>
            </label>
            <p className="hint">Si el servidor admite menos, se usan las que deje.</p>
            {limit("uploadLimit", "Velocidad máxima de subida")}
            {limit("downloadLimit", "Velocidad máxima de bajada")}
            <p className="hint">El límite se reparte entre todo lo que se esté copiando.</p>
          </>
        );
      case "Avisos":
        return (
          <>
            <label className="check">
              <input
                type="checkbox"
                checked={s.notifyFinished}
                onChange={(e) => set({ notifyFinished: e.target.checked })}
              />
              Avisar en Windows cuando termine una transferencia larga
            </label>
            <p className="hint">Solo si dura más de medio minuto y estás usando otro programa.</p>
            <label className="check">
              <input type="checkbox" checked={updates} onChange={(e) => setUpdates(e.target.checked)} />
              Avisar al abrir si hay una versión nueva
            </label>
          </>
        );
      case "Proxy":
        return (
          <>
            <label>
              Salir por un proxy
              <select
                value={s.proxy?.kind ?? ""}
                onChange={(e) => {
                  const kind = e.target.value as Proxy["kind"] | "";
                  if (kind === "") return set({ proxy: null });
                  const before = s.proxy ?? { host: "", user: "", hasPassword: false };
                  set({ proxy: { ...before, kind, port: PORTS[kind] } });
                }}
              >
                <option value="">No</option>
                <option value="socks5">SOCKS5</option>
                <option value="http">HTTP</option>
              </select>
            </label>
            {s.proxy && (
              <>
                <div className="fields">
                  <label className="grow">
                    Servidor
                    <input
                      required
                      spellCheck={false}
                      placeholder="proxy.ejemplo.es"
                      value={s.proxy.host}
                      onChange={(e) => setProxy({ host: e.target.value })}
                    />
                  </label>
                  <label className="port">
                    Puerto
                    <input
                      required
                      type="number"
                      min={1}
                      max={65535}
                      value={s.proxy.port || ""}
                      onChange={(e) => setProxy({ port: Number(e.target.value) })}
                    />
                  </label>
                </div>
                <div className="fields">
                  <label className="grow">
                    Usuario (opcional)
                    <input
                      spellCheck={false}
                      autoComplete="off"
                      value={s.proxy.user}
                      onChange={(e) => setProxy({ user: e.target.value })}
                    />
                  </label>
                  <label className="grow">
                    Contraseña
                    <input
                      type="password"
                      autoComplete="off"
                      placeholder={s.proxy.hasPassword ? "Guardada en Windows" : ""}
                      value={proxyPassword ?? ""}
                      onChange={(e) =>
                        setProxyPassword(e.target.value || (s.proxy?.hasPassword ? null : ""))
                      }
                    />
                  </label>
                </div>
                <p className="hint">
                  Lo usan todos los sitios, salvo los que tengan marcado conectar sin él.
                </p>
              </>
            )}
          </>
        );
      case "Lista común":
        return (
          <>
            <p>
              Una carpeta de red con los sitios que comparte todo el equipo. Quien elija la misma
              carpeta verá los mismos sitios.
            </p>
            <div className="fields">
              <label className="grow">
                Carpeta
                <input
                  spellCheck={false}
                  placeholder="Ninguna"
                  value={s.sharedDir ?? ""}
                  onChange={(e) => set({ sharedDir: e.target.value || null })}
                />
              </label>
              <button type="button" onClick={() => void pickShared()}>
                Elegir…
              </button>
            </div>
            <p className="hint">
              Después, marca <b>En la lista común</b> en cada sitio que quieras compartir. Las
              contraseñas no se guardan ahí. Quien pueda escribir en la carpeta podrá cambiar la lista.
            </p>
          </>
        );
    }
  };

  return (
    <Modal title="Ajustes" wide onClose={onClose}>
      {settings && (
        <form onSubmit={(e) => void save(e)}>
          <div className="manual settings">
            <nav aria-label="Secciones">
              {SECTIONS.map((name) => (
                <button
                  key={name}
                  type="button"
                  aria-current={name === section ? "page" : undefined}
                  onClick={(e) => {
                    // Lo que falte por rellenar tiene que estar a la vista para poder señalarlo.
                    if (e.currentTarget.form!.reportValidity()) setSection(name);
                  }}
                >
                  {name}
                </button>
              ))}
            </nav>
            <div className="form">{body(settings)}</div>
          </div>
          {error && (
            <p className="notice error" role="alert">
              {error}
            </p>
          )}
          <div className="actions">
            <button type="button" onClick={onClose}>
              Cancelar
            </button>
            <button type="submit" className="primary">
              Guardar
            </button>
          </div>
        </form>
      )}
    </Modal>
  );
}
