-- Game packages beside cartridges, and what gay-shelf/1 lists
-- (docs/shelf-format.md). A game's `scene` is ''.
ALTER TABLE shelf_carts ADD COLUMN kind TEXT NOT NULL DEFAULT 'assets';
ALTER TABLE shelf_carts ADD COLUMN category TEXT;
ALTER TABLE shelf_carts ADD COLUMN game_id TEXT;
ALTER TABLE shelf_carts ADD COLUMN version TEXT;
ALTER TABLE shelf_carts ADD COLUMN engine TEXT;
ALTER TABLE shelf_carts ADD COLUMN requires TEXT;
ALTER TABLE shelf_carts ADD COLUMN signer TEXT;
