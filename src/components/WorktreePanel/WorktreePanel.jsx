import { useState } from "react";
import { useNavigate } from "react-router";
import { useRepoStore } from "../../store/repoStore";
import "./WorktreePanel.css";

export function WorktreePanel() {
  const navigate = useNavigate();

  const activeRepoId = useRepoStore((s) => s.activeRepoId);
  const slice = useRepoStore((s) => s.repos[activeRepoId]);
  const addWorktree = useRepoStore((s) => s.addWorktree);
  const removeWorktree = useRepoStore((s) => s.removeWorktree);
  const openRepo = useRepoStore((s) => s.openRepo);
  const busy = useRepoStore((s) => s.busy);

  const [showAddForm, setShowAddForm] = useState(false);
  const [worktreePath, setWorktreePath] = useState("");
  const [branch, setBranch] = useState("");
  const [createBranch, setCreateBranch] = useState(true);

  if (!slice || !slice.repo) return null;

  const worktrees = slice.worktrees || [];

  const handleOpenAsRepo = async (path) => {
    const success = await openRepo(path);
    if (success) {
      const activeId = useRepoStore.getState().activeRepoId;
      if (activeId) {
        navigate(`/repo/${encodeURIComponent(activeId)}`);
      }
    }
  };

  const handleAdd = async (e) => {
    e.preventDefault();
    const trimmedPath = worktreePath.trim();
    const trimmedBranch = branch.trim();
    if (!trimmedPath || !trimmedBranch) return;
    const ok = await addWorktree(trimmedPath, trimmedBranch, createBranch);
    if (ok) {
      setWorktreePath("");
      setBranch("");
      setShowAddForm(false);
    }
  };

  return (
    <div className="worktree-panel">
      <div className="worktree-header">
        <span className="section-label">Worktrees ({worktrees.length})</span>
        <button
          className="ghost icon-btn-boxed"
          title="Add worktree"
          disabled={busy}
          onClick={() => setShowAddForm((open) => !open)}
        >
          {showAddForm ? "−" : "+"}
        </button>
      </div>

      {showAddForm && (
        <form className="worktree-form" onSubmit={handleAdd}>
          <input
            type="text"
            className="worktree-input"
            placeholder="Worktree path (e.g. ../feat-wt)"
            value={worktreePath}
            onChange={(e) => setWorktreePath(e.target.value)}
          />
          <input
            type="text"
            className="worktree-input"
            placeholder="Branch name"
            value={branch}
            onChange={(e) => setBranch(e.target.value)}
          />
          <label className="worktree-checkbox">
            <input
              type="checkbox"
              checked={createBranch}
              onChange={(e) => setCreateBranch(e.target.checked)}
            />
            <span>Create new branch</span>
          </label>
          <div className="worktree-form-actions">
            <button
              type="submit"
              className="primary sm"
              disabled={busy || !worktreePath.trim() || !branch.trim()}
            >
              Add Worktree
            </button>
            <button type="button" className="ghost sm" onClick={() => setShowAddForm(false)}>
              Cancel
            </button>
          </div>
        </form>
      )}

      {worktrees.length === 0 ? (
        <div className="worktree-empty text-dim">No worktrees found</div>
      ) : (
        <ul className="worktree-list">
          {worktrees.map((wt) => {
            const shortHead = wt.head ? wt.head.slice(0, 7) : "";
            const label = wt.branch || (wt.detached ? "detached HEAD" : wt.path.split("/").pop());

            return (
              <li key={wt.path} className="worktree-item">
                <div className="worktree-info">
                  <div className="worktree-title-row">
                    <span className="worktree-name truncate" title={wt.path}>
                      {label}
                    </span>
                    {shortHead && <span className="worktree-sha">{shortHead}</span>}
                  </div>
                  <div className="worktree-path text-dim truncate" title={wt.path}>
                    {wt.path}
                  </div>
                  <div className="worktree-badges">
                    {wt.isPrimary && <span className="badge badge-success">Primary</span>}
                    {wt.detached && <span className="badge badge-warning">Detached</span>}
                    {wt.locked && <span className="badge badge-warning">Locked</span>}
                    {wt.prunable && <span className="badge badge-danger">Prunable</span>}
                  </div>
                </div>

                {!wt.isPrimary && (
                  <div className="worktree-actions">
                    <button
                      className="ghost sm"
                      disabled={busy}
                      title="Open worktree as a separate repository tab"
                      onClick={() => handleOpenAsRepo(wt.path)}
                    >
                      Open
                    </button>
                    <button
                      className="ghost sm"
                      disabled={busy}
                      title="Remove worktree"
                      onClick={() => removeWorktree(wt.path, false)}
                    >
                      Remove
                    </button>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

export default WorktreePanel;
