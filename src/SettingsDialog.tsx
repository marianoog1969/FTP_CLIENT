import { useEffect, useState, type FormEvent } from "react";
import { api, errorText, type Settings } from "./api";
import { Modal } from "./Dialogs";

interface Props {
  notify: boolean;
  onNotify: (notify: boolean) => void;
  onClose: () => void;
}

export function SettingsDialog({ notify, onNotify, onClose }: Props) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [updates, setUpdates] = useState(notify);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void api.getSettings().then(setSettings);
  }, []);

  const save = async (event: FormEvent) => {
    event.preventDefault();
    try {
      await api.saveSettings(settings!);
      onNotify(updates);
      onClose();
    } catch (e) {
      setError(errorText(e));
    }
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
          onChange={(e) => setSettings((s) => s && { ...s, [key]: Number(e.target.value) })}
        />
        KB por segundo
      </span>
    </label>
  );

  return (
    <Modal title="Ajustes" onClose={onClose}>
      {settings && (
        <form className="settings" onSubmit={(e) => void save(e)}>
          <label>
            Archivos a la vez en cada conexión
            <select
              autoFocus
              value={settings.connections}
              onChange={(e) => setSettings({ ...settings, connections: Number(e.target.value) })}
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
          <label className="check">
            <input type="checkbox" checked={updates} onChange={(e) => setUpdates(e.target.checked)} />
            Avisar al abrir si hay una versión nueva
          </label>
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
