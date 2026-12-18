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
  const [busy, setBusy] = useState(false);
  const [pendingFolder, setPendingFolder] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    libraryInfo()
      .then((next) => {
        if (active) {
          setInfo(next);
        }
      })
      .catch((err: unknown) => {
        if (active) {
          onError(toCommandError(err));
        }
      });
    return () => {
      active = false;
    };
  }, [onError]);

  async function refresh() {
    try {
      setInfo(await libraryInfo());
    } catch (err) {
      onError(toCommandError(err));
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
      await setLibraryRoot(pendingFolder);
      setPendingFolder(null);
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

  if (info === null) {
    return (
      <section className="library-settings" aria-label="Library folder">
        <p className="library-settings-status">Checking library folder…</p>
      </section>
    );
  }

  return (
    <section className="library-settings" aria-label="Library folder">
      {info.status === "ready" ? (
        <>
          <p className="library-settings-path">
            New books are saved in <span className="library-settings-folder">{info.root}</span>
          </p>
          <button
            type="button"
            className="button"
            onClick={() => void chooseFolder()}
            disabled={busy}
          >
            Change…
          </button>
        </>
      ) : (
        <>
          <h2 className="library-settings-heading">{errorHeading(failureKind(info))}</h2>
          <p className="library-settings-message" role="alert">
            {info.message}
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
