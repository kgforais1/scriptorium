import { useEffect, useState } from "react";
import { libraryInfo, pickFolder, setLibraryRoot } from "../../lib/api";
import type { CommandError, LibraryInfo } from "../../lib/bookTypes";
import { errorHeading, toCommandError } from "../../lib/errors";
import { Modal } from "../common/Modal";
import "./home.css";

interface LibrarySettingsProps {
  /** Called when reading or changing the library folder fails. */
  onError: (error: CommandError) => void;
}

function failureKind(info: LibraryInfo): string {
  return info.status === "configError" ? "LibraryConfig" : "LibraryUnavailable";
}

/**
 * Shows where new books are saved and lets the user choose a different folder. Existing books
 * stay where they are; a switch changes only the folder for new imports.
 */
export function LibrarySettings({ onError }: Readonly<LibrarySettingsProps>) {
  const [info, setInfo] = useState<LibraryInfo | null>(null);
  const [loadError, setLoadError] = useState<CommandError | null>(null);
  const [busy, setBusy] = useState(false);
  const [pendingFolder, setPendingFolder] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    libraryInfo()
      .then((next) => {
        if (active) {
          setInfo(next);
          setLoadError(null);
        }
      })
      .catch((err: unknown) => {
        if (active) {
          const failure = toCommandError(err);
          setLoadError(failure);
          onError(failure);
        }
      });
    return () => {
      active = false;
    };
  }, [onError]);

  async function refresh() {
    try {
      const next = await libraryInfo();
      setInfo(next);
      setLoadError(null);
    } catch (err) {
      const failure = toCommandError(err);
      setLoadError(failure);
      onError(failure);
    }
  }

  async function retry() {
    if (busy) {
      return;
    }
    setBusy(true);
    try {
      await refresh();
    } finally {
      setBusy(false);
    }
  }

  async function chooseFolder() {
    if (busy) {
      return;
    }
    setBusy(true);
    try {
      const folder = await pickFolder(info?.root ?? undefined);
      if (folder !== null) {
        setPendingFolder(folder);
      }
    } catch (err) {
      onError(toCommandError(err));
    } finally {
      setBusy(false);
    }
  }

  async function confirmSwitch() {
    if (pendingFolder === null || busy) {
      return;
    }
    setBusy(true);
    try {
      const result = await setLibraryRoot(pendingFolder);
      setPendingFolder(null);
      // Apply the confirmed root immediately so a failed refresh cannot leave the old path
      // on screen; the refresh below only updates derived data such as the book count.
      setInfo({
        status: "ready",
        root: result.root,
        message: "",
        bookCount: info?.bookCount ?? 0,
      });
      setLoadError(null);
      await refresh();
    } catch (err) {
      onError(toCommandError(err));
    } finally {
      setBusy(false);
    }
  }

  function cancelSwitch() {
    if (!busy) {
      setPendingFolder(null);
    }
  }

  let failure: { heading: string; message: string } | null = null;
  if (info === null) {
    if (loadError !== null) {
      failure = { heading: errorHeading(loadError.kind), message: loadError.message };
    }
  } else if (info.status !== "ready") {
    failure = { heading: errorHeading(failureKind(info)), message: info.message };
  }

  return (
    <section className="library-settings" aria-label="Library folder">
      {failure !== null && (
        <>
          <h2 className="library-settings-heading">{failure.heading}</h2>
          <p className="library-settings-message" role="alert">
            {failure.message}
          </p>
          <div className="library-settings-actions">
            <button
              type="button"
              className="button"
              onClick={() => void retry()}
              disabled={busy}
            >
              Retry
            </button>
            <button
              type="button"
              className="button"
              onClick={() => void chooseFolder()}
              disabled={busy}
            >
              Choose folder
            </button>
          </div>
        </>
      )}
      {failure === null && info === null && (
        <p className="library-settings-status">Checking library folder…</p>
      )}
      {failure === null && info !== null && info.status === "ready" && (
        <>
          <p className="library-settings-path">
            New books are saved in <span className="library-settings-folder">{info.root}</span>
          </p>
          {info.message !== "" && (
            <output className="library-settings-message library-settings-warning">
              {info.message}
            </output>
          )}
          <button
            type="button"
            className="button"
            onClick={() => void chooseFolder()}
            disabled={busy}
          >
            Change…
          </button>
        </>
      )}
      {pendingFolder !== null && (
        <Modal title="Use this folder for new books?" onClose={busy ? null : cancelSwitch}>
          <p className="modal-message">
            New books will be saved in{" "}
            <span className="library-settings-folder">{pendingFolder}</span>.
          </p>
          <p className="modal-message">Existing books stay where they are.</p>
          <div className="modal-actions">
            <button type="button" className="button" onClick={cancelSwitch} disabled={busy}>
              Cancel
            </button>
            <button
              type="button"
              className="button primary"
              onClick={() => void confirmSwitch()}
              disabled={busy}
            >
              {busy ? "Switching…" : "Use this folder"}
            </button>
          </div>
        </Modal>
      )}
    </section>
  );
}
