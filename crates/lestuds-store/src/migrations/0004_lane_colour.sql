-- 0004_lane_colour.sql — a lane may carry a chosen colour.

-- NULL means Automatic: the colour follows the lane's position, as before.
ALTER TABLE sections ADD COLUMN colour INTEGER CHECK (colour IS NULL OR colour BETWEEN 0 AND 7);
