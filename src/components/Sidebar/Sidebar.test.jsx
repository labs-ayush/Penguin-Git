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
import { commit, setStore } from "../../test/helpers";
import Sidebar from "./Sidebar";
import { useRepoStore } from "../../store/repoStore";

function stubRun() {
  useRepoStore.setState({
    run: vi.fn(async (operation) => {
      await operation("/repo");
      return true;
    }),
  });
}

describe("Sidebar", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    setStore();
    stubRun();
  });

  it("renders nothing when no repository is open", () => {
    setStore({ repo: null });
    const { container } = render(<Sidebar />);
    expect(container).toBeEmptyDOMElement();
  });

  it("names the open repository, shows real commit count, and omits mockup data", () => {
    setStore({
      commits: [commit("aaaaaaa1", "first"), commit("bbbbbbb2", "second")],
    });
    stubRun();
    render(<Sidebar />);
    expect(screen.getByTitle("/repo")).toHaveTextContent("repo");
    expect(screen.getByText("2/2")).toBeInTheDocument();
    expect(screen.queryByText(/AlexLatham/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/support\.gitkraken\.com/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/#780 Updates/i)).not.toBeInTheDocument();
  });

  it("shows real tags derived from commit refs and filters them", () => {
    setStore({
      commits: [
        commit("aaaaaaa1", "release 1.2", { refs: ["HEAD -> main", "tag: v1.2.0"] }),
        commit("bbbbbbb2", "release 1.1", { refs: ["tag: v1.1.1"] }),
      ],
    });
    stubRun();
    render(<Sidebar />);

    expect(screen.getByText("v1.2.0")).toBeInTheDocument();
    expect(screen.getByText("v1.1.1")).toBeInTheDocument();

    fireEvent.change(screen.getByPlaceholderText(/filter branches, tags, remotes/i), {
      target: { value: "1.2" },
    });
    expect(screen.getByText("v1.2.0")).toBeInTheDocument();
    expect(screen.queryByText("v1.1.1")).not.toBeInTheDocument();
    expect(screen.getByText(/tags \(1\/2\)/i)).toBeInTheDocument();
  });

  it("shows GitHub as connected when the keyring has a saved token", async () => {
    git.getGithubToken.mockResolvedValue(true);
    render(<Sidebar />);
    expect(await screen.findByText("Connected")).toBeInTheDocument();
    expect(git.getGithubToken).toHaveBeenCalled();
  });

  it("shows GitHub as not set when no token is saved", async () => {
    git.getGithubToken.mockResolvedValue(false);
    render(<Sidebar />);
    expect(await screen.findByText("Not Set")).toBeInTheDocument();
  });

  describe("remotes list", () => {
    it("stays collapsed until asked for", () => {
      setStore({
        remotes: [
          {
            name: "origin",
            fetchUrl: "git@example.invalid:me/repo.git",
            pushUrl: "git@example.invalid:me/repo.git",
          },
        ],
      });
      stubRun();

      render(<Sidebar />);
      expect(screen.queryByText("origin")).not.toBeInTheDocument();

      fireEvent.click(screen.getByText(/remotes \(1\)/i));
      expect(screen.getByText("origin")).toBeInTheDocument();
    });

    it("reports having no remotes", () => {
      render(<Sidebar />);
      fireEvent.click(screen.getByText(/remotes \(0\)/i));

      expect(screen.getByText(/no remotes/i)).toBeInTheDocument();
    });
  });
});
