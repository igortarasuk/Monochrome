ALTER TABLE memory ADD COLUMN audience TEXT CHECK (audience IN ('team', 'personal'));
ALTER TABLE skill ADD COLUMN audience TEXT CHECK (audience IN ('team', 'personal'));
