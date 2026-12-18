import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi, beforeEach } from "vitest";
import AiPanel from "./AiPanel";
import * as tauriBridge from "../../services/tauriBridge";

vi.mock("../../services/tauriBridge", () => ({
  getAiConfig: vi.fn(),
  saveAiConfig: vi.fn(),
  testAiConnection: vi.fn(),
}));

describe("AiPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    tauriBridge.getAiConfig.mockResolvedValue({
      provider: "anthropic",
      model: "my-custom-model",
      has_key: true,
    });
    tauriBridge.saveAiConfig.mockResolvedValue({
      provider: "anthropic",
      model: "my-custom-model",
      has_key: true,
    });
  });

  it("won't save a blank custom model name", async () => {
    render(<AiPanel />);
    const input = await screen.findByDisplayValue("my-custom-model");

    fireEvent.change(input, { target: { value: "   " } });

    expect(screen.getByText("Save Configuration")).toBeDisabled();
    expect(screen.getByText("Test Connection")).toBeDisabled();
    expect(screen.getByText(/Enter a model name/)).toBeInTheDocument();

    fireEvent.submit(input.closest("form"));
    expect(tauriBridge.saveAiConfig).not.toHaveBeenCalled();
  });

  it("saves a custom model name without surrounding spaces", async () => {
    render(<AiPanel />);
    const input = await screen.findByDisplayValue("my-custom-model");

    fireEvent.change(input, { target: { value: "  my-other-model  " } });
    fireEvent.click(screen.getByText("Save Configuration"));

    expect(tauriBridge.saveAiConfig).toHaveBeenCalledWith("anthropic", "my-other-model", undefined);
  });
});
