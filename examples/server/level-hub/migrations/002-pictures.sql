-- Does a level have a screenshot? The file is the blob levels/<id>/picture.
ALTER TABLE levels ADD COLUMN picture INTEGER NOT NULL DEFAULT 0;
