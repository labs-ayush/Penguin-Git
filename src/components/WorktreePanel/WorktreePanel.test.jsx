import { render as rtlRender, screen, fireEvent } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { describe, it, expect, vi, beforeEach } from "vitest";

function render(ui, options) {
  return rtlRender(<MemoryRouter>{ui}</MemoryRouter>, options);
}

vi.mock("../../services/tauriBridge", async () => {
  const { makeBridgeMock } = await import("../../test/bridgeMock");
  return makeBridgeMock();
});

import * as git from "../../services/tauriBridge";
import { setStore, captureRunCalls } from "../../test/helpers";
import WorktreePanel from "./WorktreePanel";

describe("WorktreePanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    setStore();
    captureRunCalls();
  });

  it("shows empty state when there are no worktrees", () => {
    render(<WorktreePanel />);
    expect(screen.getByText(/worktrees \(0\)/i)).toBeInTheDocument();
    expect(screen.getByText(/no worktrees found/i)).toBeInTheDocument();
  });

  it("lists primary and linked worktrees with badges and actions", () => {
    setStore({
      worktrees: [
        {
          path: "/repo",
          head: "1111111abcdef",
          branch: "main",
          detached: false,
          bare: false,
          locked: false,
          prunable: false,
          isPrimary: true,
        },
        {
          path: "/repo-feat",
          head: "2222222abcdef",
          branch: "feat/demo",
          detached: false,
          bare: false,
          locked: true,
          prunable: false,
          isPrimary: false,
        },
      ],
    });
    captureRunCalls();

    render(<WorktreePanel />);
    expect(screen.getByText("main")).toBeInTheDocument();
    expect(screen.getByText("Primary")).toBeInTheDocument();
    expect(screen.getByText("feat/demo")).toBeInTheDocument();
    expect(screen.getByText("Locked")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    expect(git.removeWorktree).toHaveBeenCalledWith("/repo", "/repo-feat", false);
  });

  it("submits the add worktree form", () => {
    render(<WorktreePanel />);
    fireEvent.click(screen.getByTitle("Add worktree"));
    fireEvent.change(screen.getByPlaceholderText(/worktree path/i), {
      target: { value: "../feat-wt" },
    });
    fireEvent.change(screen.getByPlaceholderText(/branch name/i), {
      target: { value: "feat/wt" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Add Worktree" }));

    expect(git.addWorktree).toHaveBeenCalledWith("/repo", "../feat-wt", "feat/wt", true);
  });
});
