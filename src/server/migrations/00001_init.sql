-- +goose Up
CREATE TABLE users (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    email         text NOT NULL,
    password_hash text NOT NULL,
    role          text NOT NULL CHECK (role IN ('admin', 'analyst')),
    created_at    timestamptz NOT NULL DEFAULT now(),
    disabled_at   timestamptz
);

CREATE UNIQUE INDEX users_email_key ON users (lower(email));

CREATE TABLE agents (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    hostname      text NOT NULL,
    os            text,
    agent_version text,
    token_hash    text NOT NULL UNIQUE,
    last_seen_at  timestamptz,
    enrolled_at   timestamptz NOT NULL DEFAULT now(),
    revoked_at    timestamptz
);

CREATE TABLE pairing_tokens (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    token_hash text NOT NULL UNIQUE,
    created_by uuid NOT NULL REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    used_at    timestamptz,
    agent_id   uuid REFERENCES agents (id),
    CHECK ((used_at IS NULL) = (agent_id IS NULL))
);

CREATE TABLE watched_paths (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    path       text NOT NULL CHECK (path LIKE '/%'),
    recursive  boolean NOT NULL DEFAULT true,
    agent_id   uuid REFERENCES agents (id),
    created_by uuid NOT NULL REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE NULLS NOT DISTINCT (path, agent_id)
);

CREATE TABLE whitelist_entries (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    kind        text NOT NULL CHECK (kind IN ('usb_serial', 'executable')),
    value       text NOT NULL,
    description text,
    agent_id    uuid REFERENCES agents (id),
    created_by  uuid NOT NULL REFERENCES users (id),
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE NULLS NOT DISTINCT (kind, value, agent_id)
);

CREATE TABLE rules (
    id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name           text NOT NULL,
    enabled        boolean NOT NULL DEFAULT true,
    kind           text NOT NULL CHECK (kind IN ('severity', 'correlation')),
    severity       text NOT NULL CHECK (severity IN ('low', 'medium', 'critical')),
    match          jsonb NOT NULL,
    then_match     jsonb,
    window_seconds integer CHECK (window_seconds > 0),
    created_by     uuid NOT NULL REFERENCES users (id),
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now(),
    CHECK (
        (kind = 'severity' AND then_match IS NULL AND window_seconds IS NULL)
        OR (kind = 'correlation' AND then_match IS NOT NULL AND window_seconds IS NOT NULL)
    )
);

CREATE TABLE settings (
    key        text PRIMARY KEY,
    value      jsonb NOT NULL,
    updated_by uuid REFERENCES users (id),
    updated_at timestamptz NOT NULL DEFAULT now()
);

INSERT INTO settings (key, value) VALUES ('event_retention_days', 'null');

CREATE TABLE events (
    id          uuid PRIMARY KEY,
    agent_id    uuid NOT NULL REFERENCES agents (id),
    probe       text NOT NULL CHECK (probe IN ('usb', 'file', 'process')),
    action      text NOT NULL CHECK (
        (probe = 'usb' AND action IN ('plugged', 'removed'))
        OR (probe = 'file' AND action IN ('created', 'modified', 'deleted', 'copied_to_usb'))
        OR (probe = 'process' AND action IN ('executed', 'package_installed'))
    ),
    occurred_at timestamptz NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now(),
    username    text,
    whitelisted boolean NOT NULL DEFAULT false,
    details     jsonb NOT NULL DEFAULT '{}'
);

CREATE INDEX events_agent_occurred_idx ON events (agent_id, occurred_at DESC);
CREATE INDEX events_probe_occurred_idx ON events (probe, occurred_at DESC);
CREATE INDEX events_occurred_idx ON events (occurred_at);

CREATE TABLE alerts (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    rule_id     uuid NOT NULL REFERENCES rules (id),
    agent_id    uuid NOT NULL REFERENCES agents (id),
    severity    text NOT NULL CHECK (severity IN ('low', 'medium', 'critical')),
    status      text NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'in_progress', 'resolved', 'false_positive')),
    title       text NOT NULL,
    assigned_to uuid REFERENCES users (id),
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    CHECK (status <> 'in_progress' OR assigned_to IS NOT NULL)
);

CREATE INDEX alerts_status_severity_created_idx ON alerts (status, severity, created_at DESC);
CREATE INDEX alerts_agent_created_idx ON alerts (agent_id, created_at DESC);
CREATE INDEX alerts_assigned_to_idx ON alerts (assigned_to);

CREATE TABLE alert_events (
    alert_id uuid NOT NULL REFERENCES alerts (id) ON DELETE CASCADE,
    event_id uuid NOT NULL REFERENCES events (id),
    PRIMARY KEY (alert_id, event_id)
);

CREATE INDEX alert_events_event_idx ON alert_events (event_id);

CREATE TABLE alert_notes (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    alert_id   uuid NOT NULL REFERENCES alerts (id) ON DELETE CASCADE,
    author_id  uuid NOT NULL REFERENCES users (id),
    body       text NOT NULL CHECK (length(body) > 0),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX alert_notes_alert_idx ON alert_notes (alert_id, created_at);

CREATE TABLE audit_log (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor_id    uuid REFERENCES users (id),
    action      text NOT NULL,
    entity_type text NOT NULL,
    entity_id   text NOT NULL,
    before      jsonb,
    after       jsonb,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX audit_log_entity_idx ON audit_log (entity_type, entity_id);

-- +goose Down
DROP TABLE audit_log;
DROP TABLE alert_notes;
DROP TABLE alert_events;
DROP TABLE alerts;
DROP TABLE events;
DROP TABLE settings;
DROP TABLE rules;
DROP TABLE whitelist_entries;
DROP TABLE watched_paths;
DROP TABLE pairing_tokens;
DROP TABLE agents;
DROP TABLE users;
