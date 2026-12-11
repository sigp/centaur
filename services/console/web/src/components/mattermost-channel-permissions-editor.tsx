import {
  SlackChannelPermissionsEditor,
  type SlackChannelPermissionRow,
  type SlackChannelPermissionsEditorProps,
} from "@/components/slack-channel-permissions-editor";
import { MATTERMOST_CHANNEL_ID_PATTERN } from "@/components/mattermost-channel-picker";

export type MattermostChannelPermissionRow = SlackChannelPermissionRow;

type MattermostChannelPermissionsEditorProps = Omit<
  SlackChannelPermissionsEditorProps,
  "providerName" | "labelPrefix" | "idPattern" | "preserveCase" | "idPrefix" | "note" | "directMessageOwnerName"
>;

/** The Slack permissions editor configured for Mattermost channels. */
export function MattermostChannelPermissionsEditor(props: MattermostChannelPermissionsEditorProps) {
  return (
    <SlackChannelPermissionsEditor
      {...props}
      providerName="Mattermost"
      labelPrefix="~"
      idPattern={MATTERMOST_CHANNEL_ID_PATTERN}
      preserveCase
      idPrefix="mattermost"
      note="The conversation's own channel is always allowed. All other channels require a grant, including public channels the bot has joined."
    />
  );
}
