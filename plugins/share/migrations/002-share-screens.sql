-- For the operator's page (plugins/share/server/40-share-screens.ys): when a report
-- was put aside as dealt with, and how big its files are together.
ALTER TABLE share_reports ADD COLUMN handled INTEGER;
ALTER TABLE share_reports ADD COLUMN size INTEGER NOT NULL DEFAULT 0;
