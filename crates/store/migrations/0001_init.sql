CREATE TABLE trips (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  origin TEXT NOT NULL,
  destination TEXT NOT NULL,
  dates_json TEXT NOT NULL,
  cabin TEXT NOT NULL DEFAULT 'economy',
  adults INTEGER NOT NULL DEFAULT 1,
  target_price INTEGER,
  alert_below_typical INTEGER NOT NULL DEFAULT 1,
  alert_drop_pct INTEGER,
  active INTEGER NOT NULL DEFAULT 1,
  created_at TEXT NOT NULL
);
CREATE TABLE check_runs (
  id INTEGER PRIMARY KEY,
  slot_date TEXT NOT NULL,
  slot TEXT NOT NULL CHECK (slot IN ('morning','evening','manual')),
  started_at TEXT NOT NULL,
  finished_at TEXT,
  status TEXT NOT NULL CHECK (status IN ('running','ok','partial','failed')),
  detail TEXT
);
CREATE UNIQUE INDEX check_runs_slot_once ON check_runs(slot_date, slot) WHERE slot != 'manual' AND status IN ('ok','partial');
CREATE TABLE observations (
  id INTEGER PRIMARY KEY,
  trip_id INTEGER NOT NULL REFERENCES trips(id) ON DELETE CASCADE,
  run_id INTEGER NOT NULL REFERENCES check_runs(id),
  observed_at TEXT NOT NULL,
  depart_date TEXT NOT NULL,
  return_date TEXT,
  cheapest_price INTEGER,
  best_price INTEGER,
  best_effective INTEGER,
  best_json TEXT,
  typical_low INTEGER,
  typical_high INTEGER,
  source TEXT NOT NULL,
  error TEXT
);
CREATE INDEX observations_trip_time ON observations(trip_id, observed_at);
CREATE TABLE google_history (
  origin TEXT NOT NULL, destination TEXT NOT NULL, depart_date TEXT NOT NULL, return_date TEXT NOT NULL DEFAULT '',
  day TEXT NOT NULL, price INTEGER NOT NULL,
  PRIMARY KEY (origin, destination, depart_date, return_date, day)
);
CREATE TABLE alerts_sent (
  trip_id INTEGER NOT NULL REFERENCES trips(id) ON DELETE CASCADE,
  rule TEXT NOT NULL, depart_date TEXT NOT NULL, return_date TEXT NOT NULL DEFAULT '', price INTEGER NOT NULL,
  sent_at TEXT NOT NULL,
  PRIMARY KEY (trip_id, rule, depart_date, return_date, price)
);
CREATE TABLE preferences (id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL, updated_at TEXT NOT NULL);
CREATE TABLE explore_watchlist (code TEXT PRIMARY KEY, note TEXT);
