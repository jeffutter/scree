-- A stable identity for tickets and decisions, so export and import can match
-- them across machines: ids and numbers are allocated per database.
--
-- ADD COLUMN cannot add NOT NULL UNIQUE to a populated table, and rebuilding
-- the tables would cascade deletes, so after the backfill (`uuid_v7` is
-- registered by db.rs) a unique index keeps the values distinct and a virtual
-- column exists only to carry the CHECK that requires them. This also refuses
-- rows from a process that opened the database before this migration.
ALTER TABLE tickets ADD COLUMN uuid TEXT;
UPDATE tickets SET uuid = uuid_v7(unixepoch(created_at));
ALTER TABLE tickets ADD COLUMN uuid_required INTEGER
    GENERATED ALWAYS AS (1) VIRTUAL CHECK (uuid IS NOT NULL);
CREATE UNIQUE INDEX tickets_uuid ON tickets(uuid);

ALTER TABLE decisions ADD COLUMN uuid TEXT;
UPDATE decisions SET uuid = uuid_v7(unixepoch(created_at));
ALTER TABLE decisions ADD COLUMN uuid_required INTEGER
    GENERATED ALWAYS AS (1) VIRTUAL CHECK (uuid IS NOT NULL);
CREATE UNIQUE INDEX decisions_uuid ON decisions(uuid);
