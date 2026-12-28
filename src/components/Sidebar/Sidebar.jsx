import { useEffect, useMemo, useState } from "react";
import { useRepoStore } from "../../store/repoStore";
import { getGithubToken } from "../../services/tauriBridge";
import BranchPanel from "./BranchPanel";
import StashPanel from "./StashPanel";
import SubmodulePanel from "../SubmodulePanel/SubmodulePanel";
import WorktreePanel from "../WorktreePanel/WorktreePanel";
import PatchPanel from "../PatchPanel/PatchPanel";
import CloudPatches from "../CloudPatches/CloudPatches";
import "./Sidebar.css";

function extractTagsFromCommits(commits) {
  const seen = new Set();
  const tags = [];
  for (const commit of commits || []) {
    for (const ref of commit.refs || []) {
      if (ref.startsWith("tag: ")) {
        const name = ref.slice(5).trim();
        if (name && !seen.has(name)) {
          seen.add(name);
          tags.push({ name, hash: commit.shortHash || commit.hash?.slice(0, 7) || "" });
        }
      }
    }
  }
  return tags;
}

export default function Sidebar() {
  const activeRepoId = useRepoStore((s) => s.activeRepoId);
  const slice = useRepoStore((s) => s.repos[activeRepoId]);

  const [filterText, setFilterText] = useState("");
  const [showRemotes, setShowRemotes] = useState(false);
  const [showTags, setShowTags] = useState(true);
  const [showPatchModal, setShowPatchModal] = useState(false);
  const [showCloudPatches, setShowCloudPatches] = useState(false);

  // The token lives in the system keyring, not localStorage; ask the backend
  // whether one is saved.
  const [hasGithubToken, setHasGithubToken] = useState(false);
  useEffect(() => {
    let cancelled = false;
    getGithubToken()
      .then((saved) => {
        if (!cancelled) setHasGithubToken(Boolean(saved));
      })
      .catch(() => {
        if (!cancelled) setHasGithubToken(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const commits = slice?.commits;
  const allTags = useMemo(() => extractTagsFromCommits(commits), [commits]);

  if (!slice || !slice.repo) return null;
  const repo = slice.repo;
  const remotes = slice.remotes || [];
  const commitCount = (commits || []).length;

  const query = filterText.trim().toLowerCase();
  const filteredRemotes = query
    ? remotes.filter(
        (r) =>
          r.name.toLowerCase().includes(query) ||
          (r.fetchUrl && r.fetchUrl.toLowerCase().includes(query))
      )
    : remotes;

  const filteredTags = query
    ? allTags.filter((t) => t.name.toLowerCase().includes(query))
    : allTags;

  const remotesLabel = query
    ? `Remotes (${filteredRemotes.length}/${remotes.length})`
    : `Remotes (${remotes.length})`;

  const tagsLabel = query
    ? `Tags (${filteredTags.length}/${allTags.length})`
    : `Tags (${allTags.length})`;

  return (
    <aside className="sidebar panel">
      <div className="panel-header sidebar-top-header">
        <div className="sidebar-viewing-bar">
          <span className="sidebar-viewing-text" title={repo.path}>
            <span className="sidebar-repo-title">{repo.name}</span> Viewing{" "}
            <span className="viewing-count text-dim">
              {commitCount}/{commitCount}
            </span>
          </span>
        </div>
        {filterText && (
          <button className="ghost text-btn sidebar-show-all" onClick={() => setFilterText("")}>
            Clear
          </button>
        )}
      </div>

      <div className="sidebar-filter-bar">
        <div className="sidebar-filter-wrapper">
          <input
            type="search"
            className="sidebar-filter-input"
            placeholder="Filter branches, tags, remotes"
            value={filterText}
            onChange={(e) => setFilterText(e.target.value)}
          />
          <span className="filter-search-icon">🔍</span>
        </div>
      </div>

      <div className="sidebar-scroll">
        <BranchPanel filter={filterText} />
        <StashPanel />
        <SubmodulePanel />
        <WorktreePanel />

        <div className="sidebar-section">
          <button
            className="ghost sidebar-section-toggle"
            onClick={() => setShowTags((open) => !open)}
          >
            <span className="section-label">{tagsLabel}</span>
            <span className="text-dim">{showTags ? "−" : "+"}</span>
          </button>
          {showTags && (
            <ul className="sidebar-list">
              {filteredTags.length === 0 && (
                <li className="sidebar-empty text-muted">
                  {allTags.length === 0 ? "No tags." : "No matching tags."}
                </li>
              )}
              {filteredTags.map((tag) => (
                <li key={tag.name} className="sidebar-row">
                  <span className="truncate" title={tag.name}>
                    {tag.name}
                  </span>
                  {tag.hash && <span className="text-dim">{tag.hash}</span>}
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="sidebar-section">
          <div className="sidebar-section-header">
            <span className="section-label">Integrations</span>
          </div>
          <div className="sidebar-integration-row">
            <span className="integration-icon">🐙</span>
            <span className="integration-name">GitHub Token</span>
            <span className={`badge ${hasGithubToken ? "badge-green" : "badge-orange"}`}>
              {hasGithubToken ? "Connected" : "Not Set"}
            </span>
          </div>
        </div>

        <div className="sidebar-section">
          <button className="ghost sidebar-section-toggle" onClick={() => setShowPatchModal(true)}>
            <span className="section-label">📄 Share via File (Patch)</span>
          </button>
          <button
            className="ghost sidebar-section-toggle"
            onClick={() => setShowCloudPatches(true)}
          >
            <span className="section-label">☁️ Cloud Patches</span>
          </button>
        </div>

        <div className="sidebar-section">
          <button
            className="ghost sidebar-section-toggle"
            onClick={() => setShowRemotes((open) => !open)}
          >
            <span className="section-label">{remotesLabel}</span>
            <span className="text-dim">{showRemotes ? "−" : "+"}</span>
          </button>
          {showRemotes && (
            <ul className="sidebar-list">
              {filteredRemotes.length === 0 && (
                <li className="sidebar-empty text-muted">
                  {remotes.length === 0 ? "No remotes." : "No matching remotes."}
                </li>
              )}
              {filteredRemotes.map((remote) => (
                <li key={remote.name} className="sidebar-row">
                  <span className="truncate">{remote.name}</span>
                  <span className="truncate text-dim" title={remote.fetchUrl}>
                    {remote.fetchUrl}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
      <PatchPanel isOpen={showPatchModal} onClose={() => setShowPatchModal(false)} />
      <CloudPatches
        isOpen={showCloudPatches}
        onClose={() => setShowCloudPatches(false)}
        activeRepoPath={repo.path}
      />
    </aside>
  );
}
