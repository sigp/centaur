import { useQuery } from "@tanstack/react-query";
import type { ComponentProps } from "react";

import { SlackChannelPicker, type SlackChannelLoader, type SlackChannelOption } from "@/components/slack-channel-picker";
import { api } from "@/lib/api";
import { sharedKeys } from "@/lib/query-keys";

/** Mattermost channel ids are 26 lowercase alphanumeric characters. */
export const MATTERMOST_CHANNEL_ID_PATTERN = /^[a-z0-9]{26}$/;

interface MattermostChannelsResponse {
  data: SlackChannelOption[];
  meta: { catalog_error: string | null };
}

/**
 * Loader for admin pickers backed by GET /api/v1/console/mattermost_channels.
 * Pass "principal:<oid>" / "role:<oid>" to hide channels the owner already has.
 */
export function adminMattermostChannelLoader(excludeOwner?: string): SlackChannelLoader {
  return async (query, signal) => {
    const body = await api.get<MattermostChannelsResponse>(
      "/api/v1/console/mattermost_channels",
      { q: query, exclude_owner: excludeOwner },
      signal,
    );
    return { options: body.data, error: body.meta.catalog_error };
  };
}

export function useMattermostChannelNames(channelIds: string[]) {
  const ids = [...new Set(channelIds)].sort();
  return useQuery({
    queryKey: sharedKeys.mattermostChannels({ ids }),
    queryFn: async ({ signal }) => {
      const body = await api.get<MattermostChannelsResponse>(
        "/api/v1/console/mattermost_channels",
        { ids: ids.length ? ids : ["-"] },
        signal,
      );
      return {
        names: Object.fromEntries(body.data.map((channel) => [channel.channel_id, channel.name ?? channel.label])),
        catalogError: body.meta.catalog_error,
      };
    },
  });
}

type MattermostChannelPickerProps = Omit<ComponentProps<typeof SlackChannelPicker>, "pattern" | "preserveCase" | "providerName">;

/** The Slack picker configured for Mattermost: lowercase ids are kept as typed. */
export function MattermostChannelPicker(props: MattermostChannelPickerProps) {
  return (
    <SlackChannelPicker {...props} pattern={MATTERMOST_CHANNEL_ID_PATTERN} preserveCase providerName="Mattermost" />
  );
}
