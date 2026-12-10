-- Fork addition: the Mattermost channel catalog and Mattermost channel
-- permissions, mirroring slack_bot_channels and slack_channel_permissions.
-- Numbered from 1001 so upstream's sequential migrations never take its version.

CREATE TABLE public.mattermost_bot_channels (
    id bigserial PRIMARY KEY,
    channel_id character varying NOT NULL,
    team_id character varying NOT NULL,
    team_name character varying NOT NULL,
    bot_user_id character varying NOT NULL,
    name character varying NOT NULL,
    display_name character varying NOT NULL,
    private boolean DEFAULT false NOT NULL,
    archived boolean DEFAULT false NOT NULL,
    active boolean DEFAULT true NOT NULL,
    last_seen_at timestamp(6) without time zone,
    created_at timestamp(6) without time zone NOT NULL,
    updated_at timestamp(6) without time zone NOT NULL
);

CREATE UNIQUE INDEX index_mattermost_bot_channels_on_channel_id
    ON public.mattermost_bot_channels USING btree (channel_id);

CREATE INDEX index_mattermost_bot_channels_for_catalog_search
    ON public.mattermost_bot_channels USING btree (active, name);

-- Rows go with their principal or role.
CREATE TABLE public.mattermost_channel_permissions (
    id bigserial PRIMARY KEY,
    channel_id character varying NOT NULL,
    principal_id bigint REFERENCES public.principals(id) ON DELETE CASCADE,
    role_id bigint REFERENCES public.roles(id) ON DELETE CASCADE,
    upload_enabled boolean DEFAULT false NOT NULL,
    download_enabled boolean DEFAULT false NOT NULL,
    history_enabled boolean DEFAULT false NOT NULL,
    created_at timestamp(6) without time zone NOT NULL,
    updated_at timestamp(6) without time zone NOT NULL,
    CONSTRAINT mattermost_channel_permissions_exactly_one_grantee
        CHECK ((principal_id IS NOT NULL) <> (role_id IS NOT NULL))
);

CREATE UNIQUE INDEX idx_mattermost_permissions_unique_principal_channel
    ON public.mattermost_channel_permissions USING btree (principal_id, channel_id)
    WHERE (principal_id IS NOT NULL);

CREATE UNIQUE INDEX idx_mattermost_permissions_unique_role_channel
    ON public.mattermost_channel_permissions USING btree (role_id, channel_id)
    WHERE (role_id IS NOT NULL);

-- A permission change bumps each affected principal's sync_config_cache_version,
-- as 0010 does for slack_channel_permissions, so proxy-sync re-mints its token.
-- These functions are copies of the Slack ones, so an upstream change to those
-- never depends on this table.
CREATE FUNCTION public.trg_mattermost_perms_insert_sync_config()
RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE p_ids bigint[]; r_ids bigint[];
BEGIN
    SELECT array_agg(DISTINCT principal_id) FILTER (WHERE principal_id IS NOT NULL),
           array_agg(DISTINCT role_id) FILTER (WHERE role_id IS NOT NULL)
    INTO p_ids, r_ids
    FROM new_rows;
    PERFORM public.bump_sync_config_for_grantees(p_ids, r_ids);
    RETURN NULL;
END;
$$;

CREATE FUNCTION public.trg_mattermost_perms_delete_sync_config()
RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE p_ids bigint[]; r_ids bigint[];
BEGIN
    SELECT array_agg(DISTINCT principal_id) FILTER (WHERE principal_id IS NOT NULL),
           array_agg(DISTINCT role_id) FILTER (WHERE role_id IS NOT NULL)
    INTO p_ids, r_ids
    FROM old_rows;
    PERFORM public.bump_sync_config_for_grantees(p_ids, r_ids);
    RETURN NULL;
END;
$$;

CREATE FUNCTION public.trg_mattermost_perms_update_sync_config()
RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE p_ids bigint[]; r_ids bigint[];
BEGIN
    SELECT array_agg(DISTINCT pid) FILTER (WHERE pid IS NOT NULL),
           array_agg(DISTINCT rid) FILTER (WHERE rid IS NOT NULL)
    INTO p_ids, r_ids
    FROM (
        SELECT principal_id AS pid, role_id AS rid FROM old_rows
        UNION ALL
        SELECT principal_id AS pid, role_id AS rid FROM new_rows
    ) rows;
    PERFORM public.bump_sync_config_for_grantees(p_ids, r_ids);
    RETURN NULL;
END;
$$;

CREATE TRIGGER trg_mattermost_perms_ins_sync_config
    AFTER INSERT ON public.mattermost_channel_permissions
    REFERENCING NEW TABLE AS new_rows
    FOR EACH STATEMENT EXECUTE FUNCTION public.trg_mattermost_perms_insert_sync_config();

CREATE TRIGGER trg_mattermost_perms_del_sync_config
    AFTER DELETE ON public.mattermost_channel_permissions
    REFERENCING OLD TABLE AS old_rows
    FOR EACH STATEMENT EXECUTE FUNCTION public.trg_mattermost_perms_delete_sync_config();

CREATE TRIGGER trg_mattermost_perms_upd_sync_config
    AFTER UPDATE ON public.mattermost_channel_permissions
    REFERENCING OLD TABLE AS old_rows NEW TABLE AS new_rows
    FOR EACH STATEMENT EXECUTE FUNCTION public.trg_mattermost_perms_update_sync_config();
