-- Fork addition: private Mattermost channel membership for scheduled-task
-- delivery authorization, mirroring slack_bot_channels' membership columns.
-- Numbered after 1001 so upstream's sequential migrations never collide.

ALTER TABLE public.mattermost_bot_channels
    ADD COLUMN member_emails text[] DEFAULT '{}'::text[] NOT NULL,
    ADD COLUMN membership_refreshed_at timestamp(6) without time zone,
    ADD COLUMN membership_last_attempted_at timestamp(6) without time zone,
    ADD COLUMN membership_error text;

CREATE INDEX index_mattermost_bot_channels_on_member_emails
    ON public.mattermost_bot_channels USING gin (member_emails);
