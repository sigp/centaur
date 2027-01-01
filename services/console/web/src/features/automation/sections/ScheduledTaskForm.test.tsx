import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { mockApi, renderRoute } from "@/test/utils";

import type { ScheduledTask } from "../api";
import { ScheduledTaskForm } from "./ScheduledTaskForm";

const MATTERMOST_CHANNEL_ID = "abcdefghij0123456789abcdef";
const MATTERMOST_DM_ID = "zyxwvutsrq9876543210zyxwvu";

function makeTask(overrides: Partial<ScheduledTask> = {}): ScheduledTask {
  return {
    id: null,
    name: null,
    prompt: null,
    author_id: "usr_1",
    delivery_channel: null,
    delivery_mode: "channel",
    delivery_name: null,
    direct_message_user_id: null,
    delivery_providers: ["mattermost"],
    cron_expression: "0 9 * * *",
    run_at: null,
    timezone: "America/Los_Angeles",
    schedule_preset: "daily",
    schedule_label: "Daily at 9:00 PT",
    custom_days: ["1", "2", "3", "4", "5", "6", "0"],
    custom_time: "09:00",
    enabled: true,
    harness: null,
    model: null,
    reasoning: null,
    next_run_at: null,
    last_run_at: null,
    last_error: null,
    created_at: null,
    updated_at: null,
    ...overrides,
  };
}

describe("ScheduledTaskForm", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("shows Mattermost DM guidance and accepts lowercase Mattermost channel IDs", async () => {
    const api = mockApi({
      "GET /api/v1/console/scheduled_tasks/channel_options": {
        data: [
          {
            channel_id: MATTERMOST_CHANNEL_ID,
            name: "bd-updates",
            private: true,
            label: "~bd-updates",
            description: `team · ${MATTERMOST_CHANNEL_ID} · Private`,
          },
        ],
        meta: { catalog_error: null },
      },
    });
    const onSubmit = vi.fn().mockResolvedValue(undefined);

    renderRoute(
      <ScheduledTaskForm task={makeTask()} submitLabel="Create Task" onSubmit={onSubmit} />,
    );

    expect(
      screen.getByText("Send a direct message to Centaur in Mattermost to deliver to your DM."),
    ).toBeInTheDocument();

    await userEvent.type(screen.getByLabelText("Name"), "BD digest");
    await userEvent.type(screen.getByLabelText("Agent prompt"), "Summarize new leads.");

    const picker = screen.getByRole("combobox", { name: "Delivery channel" });
    await userEvent.click(picker);
    const option = await screen.findByRole("option", { name: /~bd-updates/ });
    await userEvent.click(option);

    expect(api.calls("GET /api/v1/console/scheduled_tasks/channel_options").length).toBeGreaterThan(0);

    await userEvent.click(screen.getByRole("button", { name: "Create Task" }));

    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1));
    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({
        name: "BD digest",
        prompt: "Summarize new leads.",
        delivery_mode: "channel",
        delivery_channel: MATTERMOST_CHANNEL_ID,
      }),
    );
  });

  it("preserves case for manually entered Mattermost channel IDs", async () => {
    mockApi({
      "GET /api/v1/console/scheduled_tasks/channel_options": {
        data: [],
        meta: { catalog_error: null },
      },
    });
    const onSubmit = vi.fn().mockResolvedValue(undefined);

    renderRoute(
      <ScheduledTaskForm task={makeTask()} submitLabel="Create Task" onSubmit={onSubmit} />,
    );

    await userEvent.type(screen.getByLabelText("Name"), "Manual channel");
    await userEvent.type(screen.getByLabelText("Agent prompt"), "Run check.");
    const picker = screen.getByRole("combobox", { name: "Delivery channel" });
    await userEvent.type(picker, MATTERMOST_CHANNEL_ID);

    expect(picker).toHaveValue(MATTERMOST_CHANNEL_ID);
    await userEvent.click(screen.getByRole("button", { name: "Create Task" }));

    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1));
    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({
        delivery_mode: "channel",
        delivery_channel: MATTERMOST_CHANNEL_ID,
      }),
    );
  });

  it("defaults to DM mode when the user has a verified Mattermost DM", async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    renderRoute(
      <ScheduledTaskForm
        task={makeTask({
          delivery_mode: "dm",
          direct_message_user_id: MATTERMOST_DM_ID,
        })}
        submitLabel="Create Task"
        onSubmit={onSubmit}
      />,
    );

    expect(screen.getByRole("radio", { name: "Deliver to my DM" })).toBeChecked();
    await userEvent.type(screen.getByLabelText("Name"), "Personal digest");
    await userEvent.type(screen.getByLabelText("Agent prompt"), "Check my inbox.");
    await userEvent.click(screen.getByRole("button", { name: "Create Task" }));

    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1));
    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({
        delivery_mode: "dm",
        delivery_channel: "",
      }),
    );
  });

  it("keeps Slack-only DM guidance when only Slack is configured", () => {
    renderRoute(
      <ScheduledTaskForm
        task={makeTask({ delivery_providers: ["slack"] })}
        submitLabel="Create Task"
        onSubmit={vi.fn()}
      />,
    );

    expect(
      screen.getByText("Connect your Slack account to deliver to your DM."),
    ).toBeInTheDocument();
  });
});
