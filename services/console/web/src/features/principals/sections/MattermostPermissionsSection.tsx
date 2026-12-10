import { useQueryClient } from "@tanstack/react-query";
import { useMemo } from "react";
import { toast } from "sonner";

import { MattermostChannelPermissionsEditor } from "@/components/mattermost-channel-permissions-editor";
import { adminMattermostChannelLoader, useMattermostChannelNames } from "@/components/mattermost-channel-picker";
import { errorMessage } from "@/lib/api";

import { deletePrincipalMattermostPermission, replacePrincipalMattermostPermissions } from "../api";
import type { SectionProps } from "./types";

export function MattermostPermissionsSection({ principal }: SectionProps) {
  const queryClient = useQueryClient();
  const ids = useMemo(
    () => [
      ...principal.mattermost_channel_permissions.map((row) => row.channel_id),
      ...principal.inherited_mattermost_channel_permissions.map((row) => row.channel_id),
    ],
    [principal],
  );
  const catalog = useMattermostChannelNames(ids);
  const loadOptions = useMemo(() => adminMattermostChannelLoader(`principal:${principal.id}`), [principal.id]);

  return (
    <MattermostChannelPermissionsEditor
      permissions={principal.mattermost_channel_permissions}
      inherited={principal.inherited_mattermost_channel_permissions}
      channelNames={catalog.data?.names}
      catalogError={
        catalog.isError
          ? `Could not load Mattermost channel names: ${errorMessage(catalog.error)}`
          : catalog.data?.catalogError
      }
      loadOptions={loadOptions}
      onSave={async (rows) => {
        try {
          await replacePrincipalMattermostPermissions(queryClient, principal.id, rows);
          toast.success("Updated Mattermost channel permissions.");
        } catch (error) {
          throw new Error(errorMessage(error), { cause: error });
        }
      }}
      onDelete={async (channelId) => {
        try {
          await deletePrincipalMattermostPermission(queryClient, principal.id, channelId);
          toast.success("Deleted Mattermost channel permission.");
        } catch (error) {
          toast.error(errorMessage(error));
        }
      }}
    />
  );
}
