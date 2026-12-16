-- Record whether each Hand pod was created with direct public internet egress
-- enabled so offline principals never claim warm online pods and never retain
-- an online pod after switching to offline isolation.
ALTER TABLE hand_boxes ADD COLUMN IF NOT EXISTS allow_public_egress boolean NOT NULL DEFAULT true;
