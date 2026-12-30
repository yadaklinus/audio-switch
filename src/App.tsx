import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./App.css";

type AudioDevice = {
  id: string;
  name: string;
  isDefault: boolean;
};

type MirrorStatus = {
  state: "stopped" | "starting" | "running" | "error";
  sourceName: string | null;
  targetNames: string[];
  error: string | null;
};

const EMPTY_STATUS: MirrorStatus = {
  state: "stopped",
  sourceName: null,
  targetNames: [],
  error: null,
};
const SAVED_TARGETS_KEY = "audio-switch-targets";

function readSavedTargets(): string[] {
  try {
    const saved = window.localStorage.getItem(SAVED_TARGETS_KEY);
    if (!saved) return [];
    const value: unknown = JSON.parse(saved);
    if (Array.isArray(value) && value.every((item) => typeof item === "string")) {
      return value;
    }
    throw new Error("Saved audio output choices are not valid.");
  } catch (reason) {
    if (reason instanceof SyntaxError) {
      throw new Error("Saved audio output choices could not be read.");
    }
    throw reason;
  }
}

function HeadphonesMark() {
  return (
    <svg className="headphone-mark" viewBox="0 0 36 36" fill="none" aria-hidden="true">
      <path
        className="headphone-band"
        d="M8 19v-3a10 10 0 0 1 20 0v3"
        stroke="currentColor"
        strokeWidth="2.4"
        strokeLinecap="round"
      />
      <rect x="6" y="17" width="6" height="11" rx="3" fill="currentColor" />
      <rect x="24" y="17" width="6" height="11" rx="3" fill="currentColor" />
      <path
        className="beat beat-left"
        d="M3.5 16c-1.5 1.4-1.5 4.6 0 6"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
      />
      <path
        className="beat beat-right"
        d="M32.5 16c1.5 1.4 1.5 4.6 0 6"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
      />
    </svg>
  );
}

function SpeakerIcon() {
  return (
    <svg
      className="speaker-icon"
      viewBox="0 0 24 24"
      fill="none"
      aria-hidden="true"
    >
      <path
        d="M4.5 9v6h4l5 4V5l-5 4h-4Z"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
      <path
        d="M17 9a4 4 0 0 1 0 6m2.5-8a7.5 7.5 0 0 1 0 10"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinecap="round"
      />
    </svg>
  );
}

function App() {
  const [devices, setDevices] = useState<AudioDevice[]>([]);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [status, setStatus] = useState<MirrorStatus>(EMPTY_STATUS);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [panelMotionKey, setPanelMotionKey] = useState(0);
  const [isClosing, setIsClosing] = useState(false);
  const closeTimer = useRef<number | null>(null);

  const animateOpen = useCallback(() => {
    if (closeTimer.current !== null) {
      window.clearTimeout(closeTimer.current);
      closeTimer.current = null;
    }
    setIsClosing(false);
    setPanelMotionKey((key) => key + 1);
  }, []);

  const animateClose = useCallback(() => {
    if (closeTimer.current !== null) window.clearTimeout(closeTimer.current);
    setIsClosing(true);
    closeTimer.current = window.setTimeout(() => {
      closeTimer.current = null;
      void invoke("hide_panel").catch((reason: unknown) =>
        setError(String(reason)),
      );
    }, 170);
  }, []);

  const refresh = useCallback(async () => {
    try {
      const [nextDevices, nextStatus] = await Promise.all([
        invoke<AudioDevice[]>("list_audio_devices"),
        invoke<MirrorStatus>("get_mirror_status"),
      ]);
      setDevices(nextDevices);
      setStatus(nextStatus);
      setError("");
    } catch (reason) {
      setError(String(reason));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    try {
      setSelectedIds(readSavedTargets());
    } catch (reason) {
      setError(String(reason));
    }
    void refresh();
    const poll = window.setInterval(() => void refresh(), 1500);
    let unlisten: (() => void) | undefined;
    let unlistenOpenRequest: (() => void) | undefined;
    let unlistenCloseRequest: (() => void) | undefined;
    let active = true;
    void getCurrentWindow()
      .onFocusChanged(({ payload }) => {
        if (!payload) animateClose();
      })
      .then((stopListening) => {
        if (active) unlisten = stopListening;
        else stopListening();
      })
      .catch((reason: unknown) => setError(String(reason)));
    void listen("panel-open-requested", animateOpen)
      .then((stopListening) => {
        if (active) unlistenOpenRequest = stopListening;
        else stopListening();
      })
      .catch((reason: unknown) => setError(String(reason)));
    void listen("panel-close-requested", animateClose)
      .then((stopListening) => {
        if (active) unlistenCloseRequest = stopListening;
        else stopListening();
      })
      .catch((reason: unknown) => setError(String(reason)));

    return () => {
      active = false;
      window.clearInterval(poll);
      if (closeTimer.current !== null) window.clearTimeout(closeTimer.current);
      unlisten?.();
      unlistenOpenRequest?.();
      unlistenCloseRequest?.();
    };
  }, [animateClose, animateOpen, refresh]);

  const defaultDevice = devices.find((device) => device.isDefault);
  const additionalDevices = useMemo(
    () => devices.filter((device) => !device.isDefault),
    [devices],
  );
  const activeSelectedIds = selectedIds.filter((id) =>
    additionalDevices.some((device) => device.id === id),
  );
  const mirroring = status.state === "running";
  const starting = status.state === "starting";

  function toggleDevice(id: string) {
    setSelectedIds((current) => {
      const next = current.includes(id)
        ? current.filter((value) => value !== id)
        : [...current, id];
      try {
        window.localStorage.setItem(SAVED_TARGETS_KEY, JSON.stringify(next));
      } catch (reason) {
        setError(`Could not save your output choices: ${String(reason)}`);
      }
      return next;
    });
  }

  async function toggleMirroring() {
    setBusy(true);
    setError("");
    try {
      if (mirroring || starting) {
        await invoke("stop_mirroring");
      } else {
        await invoke("start_mirroring", { targetIds: activeSelectedIds });
      }
      await refresh();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main
      key={panelMotionKey}
      className={`widget${isClosing ? " widget-closing" : " widget-opening"}`}
    >
      <header className="widget-header">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true">
            <HeadphonesMark />
          </span>
          <div className="brand-copy">
            <span className="brand-name">Audio Switch</span>
            <span className="brand-caption">Audio routing</span>
          </div>
        </div>
        <button
          className="icon-button close-button"
          onClick={animateClose}
          aria-label="Hide Audio Switch"
          title="Hide"
        >
          <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
            <path d="m5 5 10 10M15 5 5 15" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
          </svg>
        </button>
      </header>

      <section className="source-section" aria-labelledby="source-heading">
        <div className="section-kicker" id="source-heading">Default output</div>
        {loading ? (
          <div className="source-card source-loading" aria-label="Loading audio output">
            <span className="skeleton-icon" />
            <span className="skeleton-lines"><i /><i /></span>
          </div>
        ) : defaultDevice ? (
          <div className="source-card">
            <span className="device-icon source-device-icon"><SpeakerIcon /></span>
            <span className="device-copy">
              <span className="device-name">{defaultDevice.name}</span>
              <span className="device-detail">Already playing system audio</span>
            </span>
            <span className="source-live"><span />DEFAULT</span>
          </div>
        ) : (
          <div className="empty-source">Windows has no active default audio output.</div>
        )}
        <p className="source-note">
          {mirroring || starting
            ? "Stop mirroring before changing selected outputs."
            : "Your current output keeps playing. Choose other devices below to mirror its audio."}
        </p>
      </section>

      <section className="outputs-section" aria-labelledby="outputs-heading">
        <div className="outputs-heading">
          <div>
            <div className="section-kicker" id="outputs-heading">Other devices</div>
            <div className="outputs-title">Play on other devices</div>
          </div>
          <div className="output-actions">
            <span className="selection-count">
              {activeSelectedIds.length} selected
            </span>
            <button
              className="refresh-button"
              onClick={() => {
                setLoading(true);
                void refresh();
              }}
              disabled={loading}
              title="Refresh audio devices"
              aria-label="Refresh audio devices"
            >
              <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
                <path d="M16 8a6 6 0 0 0-10.2-3L4 7m0-4v4h4m-4 5a6 6 0 0 0 10.2 3L16 13m0 4v-4h-4" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
              </svg>
            </button>
          </div>
        </div>

        <div className="device-list">
          {additionalDevices.map((device) => {
            const checked = selectedIds.includes(device.id);
            return (
              <button
                className={`device-row${checked ? " device-row-selected" : ""}`}
                key={device.id}
                onClick={() => toggleDevice(device.id)}
                disabled={mirroring || starting}
                role="checkbox"
                aria-checked={checked}
              >
                <span className="device-icon"><SpeakerIcon /></span>
                <span className="device-copy">
                  <span className="device-name">{device.name}</span>
                  <span className="device-detail">Playback output</span>
                </span>
                <span className={`checkbox${checked ? " checkbox-checked" : ""}`} aria-hidden="true">
                  {checked && (
                    <svg viewBox="0 0 16 16" fill="none">
                      <path d="m3.5 8 3 3 6-6" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
                    </svg>
                  )}
                </span>
              </button>
            );
          })}
          {!loading && additionalDevices.length === 0 && (
            <div className="empty-devices">
              <span className="empty-icon"><SpeakerIcon /></span>
              <span className="empty-title">No additional outputs</span>
              <span>Connect a speaker or headset, then refresh the list.</span>
            </div>
          )}
        </div>
      </section>

      <div className={`status-line status-${status.state}`} role="status" aria-live="polite">
        <span className="status-dot" />
        <span>
          {starting
            ? "Starting audio mirror…"
            : mirroring
              ? `Mirroring to ${status.targetNames.length} ${status.targetNames.length === 1 ? "device" : "devices"}`
              : status.state === "error"
                ? "Audio mirror stopped"
                : "Ready"}
        </span>
      </div>
      {(error || status.error) && (
        <p className="error-message" role="alert">{error || status.error}</p>
      )}

      <button
        className={`mirror-button${mirroring ? " mirror-button-active" : ""}`}
        onClick={() => void toggleMirroring()}
        disabled={busy || (!mirroring && !starting && activeSelectedIds.length === 0)}
      >
        <span className="mirror-button-icon" aria-hidden="true">
          {mirroring || starting ? (
            <svg viewBox="0 0 20 20" fill="none">
              <rect x="5" y="5" width="10" height="10" rx="1.5" fill="currentColor" />
            </svg>
          ) : (
            <svg viewBox="0 0 20 20" fill="none">
              <path d="M4 10h12m0 0-4-4m4 4-4 4" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
            </svg>
          )}
        </span>
        <span>{busy ? "Please wait…" : mirroring || starting ? "Stop mirroring" : "Start mirroring"}</span>
      </button>

      <footer className="widget-footer">
        Bluetooth devices may have a short audio delay.
      </footer>
    </main>
  );
}

export default App;
