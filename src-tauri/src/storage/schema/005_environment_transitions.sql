ALTER TABLE variables ADD COLUMN required_secret INTEGER NOT NULL DEFAULT 0;
ALTER TABLE repository_variables ADD COLUMN local_required INTEGER NOT NULL DEFAULT 0;
ALTER TABLE environments ADD COLUMN archived_path TEXT;
ALTER TABLE repository_links ADD COLUMN pending_changes TEXT;
