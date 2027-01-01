-- Shared by grant reconciliation and the final proxy authorization query.
-- An email label by itself is not DM provenance. Require a current DM stamp,
-- a single verified work login and no matching team channel in the catalog.
SELECT dm.id AS principal_id, min(u.id) AS user_id
FROM principals dm
JOIN user_identities ui
  ON ui.provider = 'google' AND ui.email_verified
 AND lower(trim(ui.email)) = lower(trim(dm.labels->>'centaur.mattermost_dm_email'))
JOIN users u ON u.id = ui.user_id
WHERE dm.foreign_id ~ '^mattermost-channel-[a-z0-9]{26}$'
  AND NULLIF(trim(dm.labels->>'centaur.mattermost_dm_email'), '') IS NOT NULL
  AND dm.labels->>'email' = dm.labels->>'centaur.mattermost_dm_email'
  AND NOT EXISTS (
      SELECT 1 FROM mattermost_bot_channels ch
      WHERE dm.foreign_id = 'mattermost-channel-' || ch.channel_id
  )
GROUP BY dm.id
HAVING count(DISTINCT u.id) = 1
   AND bool_and(u.status = 'active' AND lower(trim(u.email)) = lower(trim(ui.email)))
