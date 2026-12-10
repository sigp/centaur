import { useQueryClient } from "@tanstack/react-query";
import { useMemo } from "react";
import { toast } from "sonner";

import { MattermostChannelPermissionsEditor } from "@/components/mattermost-channel-permissions-editor";
import { adminMattermostChannelLoader, useMattermostChannelNames } from "@/components/mattermost-channel-picker";
import { errorMessage } from "@/lib/api";

import { deleteRoleMattermostPermission, replaceRoleMattermostPermissions } from "../api";
import type { SectionProps } from "./types";

/** Role-owned Mattermost channel permissions: no inherited table. */
export function RoleMattermostPermissionsSection({ role }: SectionProps) {
  const queryClient = useQueryClient();
  const ids = useMemo(() => role.mattermost_channel_permissions.map((row) => row.channel_id), [role]);
  const catalog = useMattermostChannelNames(ids);
  const loadOptions = useMemo(() => adminMattermostChannelLoader(`role:${role.id}`), [role.id]);

  return (
    <MattermostChannelPermissionsEditor
      permissions={role.mattermost_channel_permissions}
      channelNames={catalog.data?.names}
      catalogError={
        catalog.isError
          ? `Could not load Mattermost channel names: ${errorMessage(catalog.error)}`
          : catalog.data?.catalogError
      }
      loadOptions={loadOptions}
      onSave={async (rows) => {
        try {
          await replaceRoleMattermostPermissions(queryClient, role.id, rows);
          toast.success("Updated Mattermost channel permissions.");
        } catch (error) {
          throw new Error(errorMessage(error), { cause: error });
        }
      }}
      onDelete={async (channelId) => {
        try {
          await deleteRoleMattermostPermission(queryClient, role.id, channelId);
          toast.success("Deleted Mattermost channel permission.");
        } catch (error) {
          toast.error(errorMessage(error));
        }
      }}
    />
  );
}
