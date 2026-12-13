import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi, beforeEach } from "vitest";
import { ConflictEditor, clearConflictDrafts } from "./ConflictEditor";
import { setStore } from "../../test/helpers";
import * as git from "../../services/tauriBridge";

vi.mock("../../services/tauriBridge", () => ({
  readConflictStages: vi.fn(),
  resolveConflict: vi.fn(),
  continueOperation: vi.fn(),
  abortOperation: vi.fn(),
  skipRebase: vi.fn(),
}));

describe("ConflictEditor Component", () => {
  const MOCK_REPO = { id: "/mock/repo", path: "/mock/repo", name: "repo", headBranch: "main" };

  beforeEach(() => {
    vi.clearAllMocks();
    clearConflictDrafts();
    setStore({
      repo: MOCK_REPO,
      operationState: {
        kind: "merge",
        headName: "feature",
        onto: null,
        conflictedPaths: ["file.txt"],
      },
    });

    git.readConflictStages.mockResolvedValue({
      path: "file.txt",
      base: "base text",
      ours: "ours text",
      theirs: "theirs text",
      hasBase: true,
      hasOurs: true,
      hasTheirs: true,
    });
  });

  it("renders 4 panes (Base, Ours, Theirs, Resolved)", async () => {
    render(<ConflictEditor path="file.txt" />);

    expect(screen.getByText("Ours (Current)")).toBeInTheDocument();
    expect(screen.getByText("Base (Ancestor)")).toBeInTheDocument();
    expect(screen.getByText("Theirs (Incoming)")).toBeInTheDocument();
    expect(screen.getByText("Resolved Result")).toBeInTheDocument();

    await waitFor(() => {
      expect(git.readConflictStages).toHaveBeenCalledWith("/mock/repo", "file.txt");
    });
  });

  it("disables Continue button when conflicts remain", () => {
    render(<ConflictEditor path="file.txt" />);
    const continueBtn = screen.getByTestId("continue-btn");
    expect(continueBtn).toBeDisabled();
  });

  it("enables Continue button when zero conflicts remain", () => {
    setStore({
      repo: MOCK_REPO,
      operationState: {
        kind: "merge",
        headName: "feature",
        onto: null,
        conflictedPaths: [],
      },
    });

    render(<ConflictEditor />);
    const continueBtn = screen.getByTestId("continue-btn");
    expect(continueBtn).not.toBeDisabled();
  });

  it("calls resolveConflict on Save & Stage click", async () => {
    git.resolveConflict.mockResolvedValue();

    render(<ConflictEditor path="file.txt" />);

    await waitFor(() => {
      expect(screen.getByDisplayValue("ours text")).toBeInTheDocument();
    });

    const saveBtn = screen.getByTestId("save-resolution-btn");
    fireEvent.click(saveBtn);

    await waitFor(() => {
      expect(git.resolveConflict).toHaveBeenCalledWith("/mock/repo", "file.txt", "ours text");
    });
  });

  it("keeps unsaved edits through a refresh and after leaving the editor", async () => {
    const { unmount } = render(<ConflictEditor path="file.txt" />);
    const editor = await screen.findByDisplayValue("ours text");
    fireEvent.change(editor, { target: { value: "my merged text" } });

    // A refresh hands the store a new repo object for the same repo.
    setStore({
      repo: { ...MOCK_REPO },
      operationState: {
        kind: "merge",
        headName: "feature",
        onto: null,
        conflictedPaths: ["file.txt"],
      },
    });
    await waitFor(() => expect(screen.getByDisplayValue("my merged text")).toBeInTheDocument());

    unmount();
    render(<ConflictEditor path="file.txt" />);
    expect(await screen.findByDisplayValue("my merged text")).toBeInTheDocument();
  });

  it("asks before aborting when there are unsaved edits", async () => {
    vi.stubGlobal(
      "confirm",
      vi.fn(() => false)
    );
    render(<ConflictEditor path="file.txt" />);
    const editor = await screen.findByDisplayValue("ours text");
    fireEvent.change(editor, { target: { value: "my merged text" } });

    fireEvent.click(screen.getByText("Abort"));

    expect(confirm).toHaveBeenCalled();
    expect(git.abortOperation).not.toHaveBeenCalled();
    vi.unstubAllGlobals();
  });

  it("scrolls ours, base and theirs together", async () => {
    const { container } = render(<ConflictEditor path="file.txt" />);
    await screen.findByDisplayValue("ours text");
    const panes = [...container.querySelectorAll(".pane-side")];
    // jsdom has no layout, so give each pane a plain scroll position.
    for (const pane of panes) {
      let top = 0;
      let left = 0;
      Object.defineProperty(pane, "scrollTop", {
        get: () => top,
        set: (v) => {
          top = v;
        },
      });
      Object.defineProperty(pane, "scrollLeft", {
        get: () => left,
        set: (v) => {
          left = v;
        },
      });
    }
    const [ours, base, theirs] = panes;

    ours.scrollTop = 120;
    ours.scrollLeft = 30;
    fireEvent.scroll(ours);

    expect(base.scrollTop).toBe(120);
    expect(theirs.scrollTop).toBe(120);
    expect(theirs.scrollLeft).toBe(30);

    // A shorter pane can't scroll as far; the browser clamps it and fires a
    // scroll event. That echo must not drag the other panes back.
    base.scrollTop = 80;
    fireEvent.scroll(base);
    expect(ours.scrollTop).toBe(120);
    expect(theirs.scrollTop).toBe(120);
  });
});
