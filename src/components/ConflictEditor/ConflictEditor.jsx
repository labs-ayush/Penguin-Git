import { useEffect, useRef, useState } from "react";
import { useRepoStore } from "../../store/repoStore";
import * as git from "../../services/tauriBridge";
import "./ConflictEditor.css";

// Unsaved edits to the resolved result, per repo and file. They live outside
// the component so that switching files, a background refresh, or leaving the
// editor and coming back doesn't throw them away. An entry goes when that
// file is saved, or when the operation is continued or aborted.
const drafts = new Map();
const draftKey = (repoId, path) => `${repoId}\u0000${path}`;

function clearRepoDrafts(repoId) {
  for (const key of [...drafts.keys()]) {
    if (key.startsWith(`${repoId}\u0000`)) drafts.delete(key);
  }
}

/** Test helper: forget every unsaved edit. */
export function clearConflictDrafts() {
  drafts.clear();
}

export function ConflictEditor({ path }) {
  const activeRepoId = useRepoStore((s) => s.activeRepoId);
  const slice = useRepoStore((s) => s.repos[activeRepoId]);
  const repo = slice?.repo;
  const operationState = slice?.operationState;
  const refresh = useRepoStore((s) => s.refresh);
  const closeConflictEditor = useRepoStore((s) => s.closeConflictEditor);

  const [stages, setStages] = useState({
    base: "",
    ours: "",
    theirs: "",
    hasBase: false,
    hasOurs: false,
    hasTheirs: false,
  });

  const [resolvedContent, setResolvedContent] = useState("");
  const [saving, setSaving] = useState(false);

  const conflictedPaths = operationState?.conflictedPaths || [];
  const activePath = path || conflictedPaths[0];

  const repoId = repo?.id;

  useEffect(() => {
    if (!repoId || !activePath) return;

    let mounted = true;
    git
      .readConflictStages(repoId, activePath)
      .then((data) => {
        if (!mounted) return;
        setStages({
          base: data.base || "",
          ours: data.ours || "",
          theirs: data.theirs || "",
          hasBase: data.hasBase ?? data.has_base ?? false,
          hasOurs: data.hasOurs ?? data.has_ours ?? false,
          hasTheirs: data.hasTheirs ?? data.has_theirs ?? false,
        });

        // Keep any unsaved edit; otherwise start from ours, else theirs.
        const draft = drafts.get(draftKey(repoId, activePath));
        setResolvedContent(draft ?? (data.ours || data.theirs || data.base || ""));
      })
      .catch((err) => console.error("Failed to read conflict stages:", err));

    return () => {
      mounted = false;
    };
    // Keyed on the repo's id, not the repo object: a refresh replaces the
    // object, and re-reading the stages then wiped the user's edits.
  }, [repoId, activePath]);

  // Ours, base and theirs scroll together so the same lines stay side by
  // side. When one pane is scrolled, the others are moved to match; the
  // scroll events those moves cause are ignored, otherwise a shorter pane
  // (which can't scroll as far) would drag the others back.
  const oursPane = useRef(null);
  const basePane = useRef(null);
  const theirsPane = useRef(null);
  const movedByUs = useRef(new Set());
  const syncScroll = (event) => {
    const source = event.currentTarget;
    if (movedByUs.current.delete(source)) return;
    for (const pane of [oursPane.current, basePane.current, theirsPane.current]) {
      if (!pane || pane === source) continue;
      const before = [pane.scrollTop, pane.scrollLeft];
      pane.scrollTop = source.scrollTop;
      pane.scrollLeft = source.scrollLeft;
      if (pane.scrollTop !== before[0] || pane.scrollLeft !== before[1]) {
        movedByUs.current.add(pane);
      }
    }
  };

  const editResolved = (text) => {
    if (repoId && activePath) drafts.set(draftKey(repoId, activePath), text);
    setResolvedContent(text);
  };

  const handlePickOurs = () => editResolved(stages.ours);
  const handlePickTheirs = () => editResolved(stages.theirs);
  const handlePickBase = () => editResolved(stages.base);

  const unsavedCount = repoId
    ? [...drafts.keys()].filter((key) => key.startsWith(`${repoId}\u0000`)).length
    : 0;

  const handleSaveResolution = async () => {
    if (!repo || !activePath) return;
    setSaving(true);
    try {
      // Must both write content AND execute git add
      await git.resolveConflict(repo.id, activePath, resolvedContent);
      drafts.delete(draftKey(repo.id, activePath));
      await refresh();
    } catch (err) {
      console.error("Failed to resolve conflict:", err);
    } finally {
      setSaving(false);
    }
  };

  const handleContinue = async () => {
    if (!repo) return;
    try {
      await git.continueOperation(repo.id);
      clearRepoDrafts(repo.id);
      await refresh();
      closeConflictEditor();
    } catch (err) {
      console.error("Failed to continue operation:", err);
    }
  };

  const handleAbort = async () => {
    if (!repo) return;
    if (unsavedCount > 0) {
      const files = unsavedCount === 1 ? "1 file" : `${unsavedCount} files`;
      if (!confirm(`Abort and lose your unsaved edits in ${files}?`)) return;
    }
    try {
      await git.abortOperation(repo.id);
      clearRepoDrafts(repo.id);
      await refresh();
      closeConflictEditor();
    } catch (err) {
      console.error("Failed to abort operation:", err);
    }
  };

  const handleSkip = async () => {
    if (!repo) return;
    try {
      await git.skipRebase(repo.id);
      await refresh();
      closeConflictEditor();
    } catch (err) {
      console.error("Failed to skip rebase:", err);
    }
  };

  const isRebase = operationState?.kind === "rebase";
  const remainingCount = conflictedPaths.length;
  const canContinue = remainingCount === 0;

  return (
    <div className="conflict-editor-container" data-testid="conflict-editor">
      <div className="conflict-banner">
        <div className="conflict-banner-info">
          <span className="conflict-badge">{operationState?.kind || "Conflict"}</span>
          <span className="conflict-count">
            {remainingCount === 0
              ? "All conflicts resolved! Ready to continue."
              : `${remainingCount} file${remainingCount === 1 ? "" : "s"} with conflicts remaining`}
          </span>
        </div>
        <div className="conflict-actions">
          {isRebase && (
            <button className="btn btn-secondary" onClick={handleSkip}>
              Skip
            </button>
          )}
          <button className="btn btn-danger" onClick={handleAbort}>
            Abort
          </button>
          <button
            className="btn btn-primary"
            disabled={!canContinue}
            onClick={handleContinue}
            data-testid="continue-btn"
          >
            Continue
          </button>
        </div>
      </div>

      {conflictedPaths.length > 0 && (
        <div className="conflict-tabs">
          {conflictedPaths.map((p) => (
            <button
              key={p}
              className={`conflict-tab ${p === activePath ? "active" : ""}`}
              onClick={() => useRepoStore.getState().openConflictEditor(p)}
            >
              {p}
            </button>
          ))}
        </div>
      )}

      {activePath ? (
        <div className="panes-grid">
          <div className="pane">
            <div className="pane-header ours">
              <span>Ours (Current)</span>
              <button className="pick-btn" onClick={handlePickOurs}>
                Pick Ours
              </button>
            </div>
            <pre className="pane-content pane-side" ref={oursPane} onScroll={syncScroll}>
              {stages.ours}
            </pre>
          </div>

          <div className="pane">
            <div className="pane-header base">
              <span>Base (Ancestor)</span>
              <button className="pick-btn" onClick={handlePickBase}>
                Pick Base
              </button>
            </div>
            <pre className="pane-content pane-side" ref={basePane} onScroll={syncScroll}>
              {stages.base}
            </pre>
          </div>

          <div className="pane">
            <div className="pane-header theirs">
              <span>Theirs (Incoming)</span>
              <button className="pick-btn" onClick={handlePickTheirs}>
                Pick Theirs
              </button>
            </div>
            <pre className="pane-content pane-side" ref={theirsPane} onScroll={syncScroll}>
              {stages.theirs}
            </pre>
          </div>

          <div className="pane pane-resolved">
            <div className="pane-header resolved">
              <span>Resolved Result</span>
              <button
                className="btn btn-primary"
                onClick={handleSaveResolution}
                disabled={saving}
                data-testid="save-resolution-btn"
              >
                {saving ? "Staging..." : "Save & Stage Resolution"}
              </button>
            </div>
            <textarea
              className="pane-content"
              value={resolvedContent}
              onChange={(e) => editResolved(e.target.value)}
              placeholder="Edit resolved content here..."
            />
          </div>
        </div>
      ) : (
        <div style={{ padding: 20, textAlign: "center" }}>
          No active conflict selected. Click Continue above to finish the operation.
        </div>
      )}
    </div>
  );
}
