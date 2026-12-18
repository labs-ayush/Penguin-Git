import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("../../services/tauriBridge", async () => {
  const { makeBridgeMock } = await import("../../test/bridgeMock");
  return makeBridgeMock();
});

import * as bridge from "../../services/tauriBridge";
import { useRepoStore } from "../../store/repoStore";
import Workspaces from "./Workspaces";

const WORKSPACES = [
  { id: "ws1", name: "Frontend", createdAt: 1_700_000_000_000 },
  { id: "ws2", name: "Backend", createdAt: 1_700_000_000_000 },
];

describe("Workspaces", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useRepoStore.setState({ recentRepos: [] });
    bridge.listWorkspaces.mockResolvedValue(WORKSPACES);
    bridge.listWorkspaceRepos.mockResolvedValue([]);
  });

  it("loads the workspace list once, not again on every selection", async () => {
    render(<Workspaces />);
    await screen.findByRole("heading", { name: /Frontend/ });

    fireEvent.click(screen.getByText(/Backend/));
    await screen.findByRole("heading", { name: /Backend/ });
    await waitFor(() => expect(bridge.listWorkspaceRepos).toHaveBeenCalledWith("ws2"));

    expect(bridge.listWorkspaces).toHaveBeenCalledTimes(1);
  });

  it("shows a renamed workspace's new name in the list", async () => {
    render(<Workspaces />);
    await screen.findByRole("heading", { name: /Frontend/ });

    bridge.listWorkspaces.mockResolvedValue([{ ...WORKSPACES[0], name: "Web" }, WORKSPACES[1]]);
    fireEvent.click(screen.getByRole("button", { name: "Rename" }));
    const input = screen.getByLabelText("Workspace name");
    fireEvent.change(input, { target: { value: "  Web  " } });
    fireEvent.submit(input.closest("form"));

    await screen.findByRole("heading", { name: /Web/ });
    expect(bridge.renameWorkspace).toHaveBeenCalledWith("ws1", "Web");
    expect(screen.queryByText(/Frontend/)).not.toBeInTheDocument();
    expect(screen.getAllByText(/Web/).length).toBeGreaterThanOrEqual(2);
  });
});
