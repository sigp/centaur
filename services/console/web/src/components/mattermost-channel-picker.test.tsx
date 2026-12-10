import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { MattermostChannelPicker } from "@/components/mattermost-channel-picker";

const noOptions = async () => ({ options: [] });
const channelId = "abcdefghij0123456789abcdef";

describe("MattermostChannelPicker", () => {
  it("keeps a typed lowercase id and accepts it", async () => {
    const onChange = vi.fn();
    const onValidityChange = vi.fn();
    render(
      <MattermostChannelPicker
        aria-label="Channel"
        loadOptions={noOptions}
        value=""
        onChange={onChange}
        onValidityChange={onValidityChange}
      />,
    );
    const input = screen.getByRole("combobox", { name: "Channel" });
    await userEvent.type(input, channelId);
    expect(input).toHaveValue(channelId);
    expect(onChange).toHaveBeenLastCalledWith(channelId);
    expect(onValidityChange).toHaveBeenLastCalledWith(true);
  });

  it("rejects an upper-cased id instead of changing it", async () => {
    const onChange = vi.fn();
    const onValidityChange = vi.fn();
    render(
      <MattermostChannelPicker aria-label="Channel" loadOptions={noOptions} value="" onChange={onChange} onValidityChange={onValidityChange} />,
    );
    await userEvent.type(screen.getByRole("combobox", { name: "Channel" }), channelId.toUpperCase());
    expect(onChange).toHaveBeenLastCalledWith("");
    expect(onValidityChange).toHaveBeenLastCalledWith(false);
  });
});
