-- Cold Hands reserve a thread before a pod exists. The reservation remains
-- exclusive while DOKS adds a node and until the binding is deleted.
ALTER TABLE hand_boxes ADD COLUMN profile text,
                       ADD COLUMN deadline timestamptz;
ALTER TABLE hand_boxes ADD CONSTRAINT hand_profile_reservation CHECK (
    (profile IS NULL AND deadline IS NULL) OR
    (profile IS NOT NULL AND deadline IS NOT NULL AND thread_key IS NOT NULL AND principal IS NOT NULL)
);
CREATE UNIQUE INDEX hand_boxes_reserved_thread_idx ON hand_boxes(thread_key)
    WHERE thread_key IS NOT NULL AND state <> 'deleting';
-- Retain only the aggregate admission count after releasing the pod.
CREATE TABLE hand_profile_usage (
    profile text NOT NULL,
    day date NOT NULL,
    starts integer NOT NULL,
    PRIMARY KEY(profile, day)
);
