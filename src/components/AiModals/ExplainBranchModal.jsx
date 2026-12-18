import { useState, useEffect } from "react";
import ReactMarkdown from "react-markdown";
import DOMPurify from "dompurify";
import * as git from "../../services/tauriBridge";
import { useRepoStore } from "../../store/repoStore";
import { useCopiedFlag } from "./useCopiedFlag";
import "./AiModals.css";

const branchCacheKey = (branchTip, targetTip) =>
  `penguingit_explain_branch_${branchTip}_${targetTip}`;

export default function ExplainBranchModal({ branch, target = "main", onClose }) {
  const activeRepoId = useRepoStore((s) => s.activeRepoId);
  const slice = useRepoStore((s) => s.repos[activeRepoId]);
  const repo = slice?.repo;

  const [explanation, setExplanation] = useState("");
  const [loading, setLoading] = useState(true);
  const [isCached, setIsCached] = useState(false);
  const [error, setError] = useState(null);
  const [copied, markCopied] = useCopiedFlag();

  useEffect(() => {
    if (!branch || !repo) return;
    let cancelled = false;

    const fetchBranchExplanation = async () => {
      setLoading(true);
      setError(null);

      // The cache is keyed by both tips, so look them up from the branch list
      // we already have and check the cache before asking the AI at all.
      const branches = useRepoStore.getState().repos[repo.id]?.branches || [];
      const tipOf = (name) => branches.find((b) => b.name === name)?.tip;
      const knownBranchTip = tipOf(branch);
      const knownTargetTip = tipOf(target);
      if (knownBranchTip && knownTargetTip) {
        const cached = localStorage.getItem(branchCacheKey(knownBranchTip, knownTargetTip));
        if (cached) {
          setExplanation(cached);
          setIsCached(true);
          setLoading(false);
          return;
        }
      }

      try {
        const res = await git.aiExplainBranch(repo.path, branch, target);
        if (cancelled) return;

        localStorage.setItem(branchCacheKey(res.branchTipSha, res.targetTipSha), res.explanation);
        setExplanation(res.explanation);
        setIsCached(false);
      } catch (err) {
        if (!cancelled) {
          setError(err.message || String(err));
        }
      } finally {
        if (!cancelled) setLoading(false);
      }
    };

    fetchBranchExplanation();

    return () => {
      cancelled = true;
    };
  }, [branch, target, repo]);

  if (!branch) return null;

  const handleCopy = () => {
    navigator.clipboard.writeText(explanation);
    markCopied();
  };

  return (
    <div className="ai-modal-overlay" onClick={onClose}>
      <div className="ai-modal" onClick={(e) => e.stopPropagation()}>
        <div className="ai-modal-header">
          <h3>
            <span>
              🌿 Explain Branch ({branch} vs {target})
            </span>
            {isCached && <span className="cache-badge">⚡ Cache Hit (Tip SHA)</span>}
          </h3>
          <button className="settings-close-btn" onClick={onClose}>
            ✕
          </button>
        </div>

        <div className="ai-modal-body">
          {loading ? (
            <div>Analyzing branch diff with AI…</div>
          ) : error ? (
            <div style={{ color: "var(--accent-red, #f87171)" }}>Error: {error}</div>
          ) : (
            <div className="ai-modal-markdown">
              <ReactMarkdown>{DOMPurify.sanitize(explanation)}</ReactMarkdown>
            </div>
          )}
        </div>

        <div className="ai-modal-footer">
          {copied && <span className="copy-toast">✓ Copied to clipboard</span>}
          <button
            type="button"
            className="btn-secondary"
            disabled={loading || !explanation}
            onClick={handleCopy}
          >
            Copy
          </button>
          <button type="button" className="btn-primary" onClick={onClose}>
            Close
          </button>
        </div>
      </div>
    </div>
  );
}
