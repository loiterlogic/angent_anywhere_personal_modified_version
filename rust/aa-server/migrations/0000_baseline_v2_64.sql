-- Consolidated Agents Anywhere v2.64 baseline schema.
-- Generated from the final v2_64 schema (all 52 tables, sequences, indexes and
-- constraints). Fresh databases apply this file once; existing Alembic v2_64
-- databases are adopted by inserting the migration receipt without replaying DDL.

--
-- PostgreSQL database dump
--


-- Dumped from database version 17.12
-- Dumped by pg_dump version 17.12

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET transaction_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

SET default_tablespace = '';

SET default_table_access_method = heap;

--
-- Name: _deprecated_app_releases; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public._deprecated_app_releases (
    platform text NOT NULL,
    version_code integer NOT NULL,
    version_name text NOT NULL,
    download_url text,
    published integer DEFAULT 0 NOT NULL,
    created_at text NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: alembic_version; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.alembic_version (
    version_num character varying(32) NOT NULL
);


--
-- Name: connector_protocol_capabilities; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.connector_protocol_capabilities (
    connector_id text NOT NULL,
    revision bigint NOT NULL,
    capabilities_json text NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: connector_runtime_catalogs; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.connector_runtime_catalogs (
    connector_id text NOT NULL,
    runtime text NOT NULL,
    runtime_id text NOT NULL,
    catalog_type text NOT NULL,
    revision bigint NOT NULL,
    catalog_json text NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: connector_runtime_types; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.connector_runtime_types (
    connector_id text NOT NULL,
    runtime_type text NOT NULL,
    implementation_type text NOT NULL,
    display_name text NOT NULL,
    description text,
    present integer DEFAULT 1 NOT NULL,
    available integer DEFAULT 1 NOT NULL,
    reason text,
    recommended integer DEFAULT 0 NOT NULL,
    recommendation_rank integer,
    discovery_json text NOT NULL,
    config_schema_json text,
    ui_schema_json text,
    defaults_json text NOT NULL,
    capabilities_json text NOT NULL,
    metadata_json text NOT NULL,
    instance_policy text NOT NULL,
    max_instances bigint,
    last_discovered_at text NOT NULL,
    created_at text NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: connector_terminal_roots; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.connector_terminal_roots (
    connector_id text NOT NULL,
    terminal_id text NOT NULL,
    session_id text NOT NULL,
    root text NOT NULL,
    cwd text NOT NULL,
    created_at text NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: connectors; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.connectors (
    id text NOT NULL,
    user_id text NOT NULL,
    name text NOT NULL,
    device_os text,
    status text NOT NULL,
    last_seen_at text,
    token_hash text NOT NULL,
    token_prefix text NOT NULL,
    revoked integer DEFAULT 0 NOT NULL,
    created_at text NOT NULL,
    updated_at text NOT NULL,
    user_preferences text,
    presence_instance_id text,
    presence_connection_id text,
    connector_kind text DEFAULT 'cli'::text NOT NULL,
    device_settings text
);


--
-- Name: device_runtimes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.device_runtimes (
    connector_id text NOT NULL,
    runtime_id text NOT NULL,
    runtime_type text NOT NULL,
    name text NOT NULL,
    name_key text NOT NULL,
    config_json text,
    active integer DEFAULT 0 NOT NULL,
    status text DEFAULT 'stopped'::text NOT NULL,
    error_json text,
    created_at text NOT NULL,
    updated_at text NOT NULL,
    phase_json text
);


--
-- Name: email_verification_codes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.email_verification_codes (
    scope text NOT NULL,
    email text NOT NULL,
    purpose text NOT NULL,
    user_id text NOT NULL,
    code_hash text NOT NULL,
    nonce text NOT NULL,
    sent_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    failed_attempts integer DEFAULT 0 NOT NULL,
    attempt_window bigint NOT NULL,
    consumed_at bigint
);


--
-- Name: email_verification_limits; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.email_verification_limits (
    key text NOT NULL,
    window_start bigint NOT NULL,
    count integer NOT NULL
);


--
-- Name: fs_preview_tokens; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.fs_preview_tokens (
    token_hash text NOT NULL,
    user_id text NOT NULL,
    connector_id text NOT NULL,
    root text NOT NULL,
    path text NOT NULL,
    expires_at text NOT NULL,
    created_at text NOT NULL,
    consumed_at text
);


--
-- Name: goal_event_outbox; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.goal_event_outbox (
    event_id text NOT NULL,
    session_id text NOT NULL,
    state_revision bigint NOT NULL,
    kind text NOT NULL,
    payload text NOT NULL,
    created_at text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt_at text NOT NULL,
    claim_owner text,
    claim_until text,
    delivered_at text
);


--
-- Name: goal_operations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.goal_operations (
    session_id text NOT NULL,
    operation_id text NOT NULL,
    fingerprint text NOT NULL,
    action text NOT NULL,
    expected_revision bigint NOT NULL,
    binding_generation bigint NOT NULL,
    state text NOT NULL,
    request_payload text NOT NULL,
    result_payload text,
    created_at text NOT NULL,
    updated_at text NOT NULL,
    finished_at text,
    CONSTRAINT goal_operations_action_check CHECK ((action = ANY (ARRAY['set'::text, 'edit'::text, 'pause'::text, 'resume'::text, 'clear'::text]))),
    CONSTRAINT goal_operations_expected_revision_check CHECK ((expected_revision >= 0)),
    CONSTRAINT goal_operations_state_check CHECK ((state = ANY (ARRAY['reserved'::text, 'dispatched'::text, 'confirmed'::text, 'rejected'::text, 'unknown'::text])))
);


--
-- Name: instance_settings; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.instance_settings (
    key text NOT NULL,
    value text NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: legacy_import_archive; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legacy_import_archive (
    source_table text NOT NULL,
    row_key text NOT NULL,
    payload_json text NOT NULL,
    archived_at text NOT NULL
);


--
-- Name: mobile_login_tokens; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mobile_login_tokens (
    token_hash text NOT NULL,
    user_id text NOT NULL,
    device_name text,
    expires_at text NOT NULL,
    created_at text NOT NULL,
    requested_at text,
    approved_at text,
    rejected_at text,
    consumed_at text
);


--
-- Name: model_usage_channels; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_usage_channels (
    user_id text NOT NULL,
    key text NOT NULL,
    group_key text,
    deleted_at timestamp with time zone
);


--
-- Name: model_usage_display; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_usage_display (
    user_id text NOT NULL,
    settings jsonb NOT NULL
);


--
-- Name: model_usage_groups; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_usage_groups (
    user_id text NOT NULL,
    key text NOT NULL,
    deleted_at timestamp with time zone
);


--
-- Name: model_usage_prices; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_usage_prices (
    id text NOT NULL,
    user_id text NOT NULL,
    model text NOT NULL,
    effective_at timestamp with time zone NOT NULL,
    rates jsonb NOT NULL,
    peak jsonb
);


--
-- Name: model_usage_rates; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_usage_rates (
    source_day text NOT NULL,
    usd_cny numeric(20,8) NOT NULL,
    fetched_at text NOT NULL
);


--
-- Name: model_usage_records; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_usage_records (
    user_id text NOT NULL,
    tool text NOT NULL,
    origin text NOT NULL,
    event_id text NOT NULL,
    occurred_at timestamp with time zone NOT NULL,
    source_day date NOT NULL,
    "precision" text NOT NULL,
    model text,
    project text,
    session_id text,
    session_key text,
    turn_id text,
    channel text,
    group_key text,
    input_tokens bigint,
    output_tokens bigint,
    cache_read_tokens bigint,
    cache_write_tokens bigint,
    reasoning_tokens bigint,
    replies bigint,
    calls bigint,
    tool_calls bigint,
    file_reads bigint,
    file_edits bigint,
    shell_commands bigint,
    price_id text,
    price_period text,
    cost_cny numeric(38,12) DEFAULT '0'::numeric NOT NULL
);


--
-- Name: oauth_accounts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.oauth_accounts (
    provider text NOT NULL,
    subject text NOT NULL,
    user_id text NOT NULL,
    email text,
    display_name text,
    created_at text NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: oauth_authorization_codes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.oauth_authorization_codes (
    code_hash text NOT NULL,
    client_id text NOT NULL,
    user_id text NOT NULL,
    redirect_uri text NOT NULL,
    scope text NOT NULL,
    code_challenge text NOT NULL,
    code_challenge_method text NOT NULL,
    expires_at text NOT NULL,
    consumed_at text,
    created_at text NOT NULL
);


--
-- Name: oauth_clients; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.oauth_clients (
    id text NOT NULL,
    name text NOT NULL,
    redirect_uris_json text NOT NULL,
    created_at text NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: pairing_codes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.pairing_codes (
    id text NOT NULL,
    code text NOT NULL,
    status text NOT NULL,
    server_url text,
    connector_id text,
    connector_token text,
    expires_at text NOT NULL,
    created_at text NOT NULL,
    claimed_at text,
    consumed_at text
);


--
-- Name: plan_documents; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plan_documents (
    session_id text NOT NULL,
    plan_id text NOT NULL,
    revision integer NOT NULL,
    content_hash text NOT NULL,
    payload text NOT NULL,
    created_at text NOT NULL
);


--
-- Name: planning_creations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.planning_creations (
    connector_id text NOT NULL,
    runtime_id text NOT NULL,
    operation_id text NOT NULL,
    fingerprint text NOT NULL,
    payload text NOT NULL
);


--
-- Name: planning_operations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.planning_operations (
    session_id text NOT NULL,
    operation_id text NOT NULL,
    fingerprint text NOT NULL,
    payload text NOT NULL
);


--
-- Name: projects; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.projects (
    id text NOT NULL,
    user_id text NOT NULL,
    connector_id text NOT NULL,
    name text NOT NULL,
    workspace_path text NOT NULL,
    workspace_key text NOT NULL,
    pinned integer DEFAULT 0 NOT NULL,
    pinned_at text,
    created_at text NOT NULL,
    updated_at text NOT NULL,
    manually_created boolean DEFAULT false NOT NULL
);


--
-- Name: retired_device_runtimes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.retired_device_runtimes (
    connector_id text NOT NULL,
    runtime_id text NOT NULL,
    retired_at text NOT NULL
);


--
-- Name: runtime_workflows; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.runtime_workflows (
    user_id text NOT NULL,
    kind text NOT NULL,
    id text NOT NULL,
    connector_id text NOT NULL,
    runtime_id text NOT NULL,
    runtime_type text NOT NULL,
    project_id text NOT NULL,
    session_id text,
    input_digest text NOT NULL,
    request_json text NOT NULL,
    result_json text NOT NULL,
    consumed_by text
);


--
-- Name: session_active_runs; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.session_active_runs (
    session_id text NOT NULL,
    runtime text NOT NULL,
    external_session_id text,
    status text NOT NULL,
    params_json text,
    started_at text NOT NULL,
    updated_at text NOT NULL,
    runtime_id text NOT NULL
);


--
-- Name: session_goal_state; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.session_goal_state (
    session_id text NOT NULL,
    current_goal_id text,
    last_outcome_goal_id text,
    revision bigint DEFAULT 0 NOT NULL,
    binding_generation bigint DEFAULT 0 NOT NULL,
    source_epoch text,
    source_revision bigint DEFAULT 0 NOT NULL,
    payload text NOT NULL,
    observed_at text NOT NULL,
    updated_at text NOT NULL,
    CONSTRAINT session_goal_state_binding_generation_check CHECK ((binding_generation >= 0)),
    CONSTRAINT session_goal_state_revision_check CHECK ((revision >= 0)),
    CONSTRAINT session_goal_state_source_revision_check CHECK ((source_revision >= 0))
);


--
-- Name: session_goals; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.session_goals (
    session_id text NOT NULL,
    goal_id text NOT NULL,
    status text NOT NULL,
    source_revision bigint NOT NULL,
    payload text NOT NULL,
    created_at text NOT NULL,
    updated_at text NOT NULL,
    ended_at text,
    CONSTRAINT session_goals_check CHECK (((status = ANY (ARRAY['complete'::text, 'failed'::text, 'cleared'::text, 'replaced'::text])) = (ended_at IS NOT NULL))),
    CONSTRAINT session_goals_source_revision_check CHECK ((source_revision >= 0)),
    CONSTRAINT session_goals_status_check CHECK ((status = ANY (ARRAY['active'::text, 'paused'::text, 'blocked'::text, 'usageLimited'::text, 'budgetLimited'::text, 'complete'::text, 'failed'::text, 'cleared'::text, 'replaced'::text])))
);


--
-- Name: session_inventory_scans; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.session_inventory_scans (
    connector_id text NOT NULL,
    runtime text NOT NULL,
    runtime_id text NOT NULL,
    scan_token text NOT NULL,
    started_seq bigint NOT NULL,
    started_at text NOT NULL
);


--
-- Name: session_planning; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.session_planning (
    session_id text NOT NULL,
    payload text NOT NULL
);


--
-- Name: session_queue_state; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.session_queue_state (
    session_id text NOT NULL,
    revision bigint DEFAULT '0'::bigint NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: session_queued_messages; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.session_queued_messages (
    id text NOT NULL,
    session_id text NOT NULL,
    created_by text NOT NULL,
    client_message_id text NOT NULL,
    content text NOT NULL,
    attachments_json text DEFAULT '[]'::text NOT NULL,
    status text NOT NULL,
    "position" bigint NOT NULL,
    interrupt_requested boolean DEFAULT false NOT NULL,
    interrupt_attempted_at text,
    resume_requested boolean DEFAULT false NOT NULL,
    claim_owner text,
    claimed_at text,
    error_json text,
    created_at text NOT NULL,
    updated_at text NOT NULL,
    CONSTRAINT ck_session_queued_messages_status CHECK ((status = ANY (ARRAY['queued'::text, 'sending'::text, 'failed'::text])))
);


--
-- Name: session_runtime_event_receipts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.session_runtime_event_receipts (
    session_id text NOT NULL,
    source_event_id text NOT NULL,
    event_digest text NOT NULL
);


--
-- Name: session_shares; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.session_shares (
    id text NOT NULL,
    user_id text NOT NULL,
    session_id text NOT NULL,
    scope text NOT NULL,
    snapshot_json text NOT NULL,
    allowed_file_ids_json text DEFAULT '[]'::text NOT NULL,
    created_at text NOT NULL
);


--
-- Name: sessions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.sessions (
    id text NOT NULL,
    connector_id text NOT NULL,
    runtime text NOT NULL,
    origin text DEFAULT 'connector_import'::text NOT NULL,
    model_selection_id text,
    permission_selection_id text,
    external_session_id text,
    title text,
    cwd text,
    status text NOT NULL,
    pinned integer DEFAULT 0 NOT NULL,
    pinned_at text,
    archived integer DEFAULT 0 NOT NULL,
    archived_at text,
    last_read_seq bigint DEFAULT 0 NOT NULL,
    last_synced_at text,
    source_observed_at text,
    last_activity_at text,
    seq bigint NOT NULL,
    updated_seq bigint NOT NULL,
    created_at text NOT NULL,
    updated_at text NOT NULL,
    timeline_reset_seq bigint DEFAULT 0 NOT NULL,
    source_state text DEFAULT 'visible'::text NOT NULL,
    source_state_at text,
    source_scan_token text,
    dsh_archive_legacy integer DEFAULT 0 NOT NULL,
    runtime_id text NOT NULL,
    latest_turn_end_seq bigint DEFAULT 0 NOT NULL,
    sort_at text,
    source_state_reason text,
    source_observation_origin text,
    seq_allocated_high bigint DEFAULT '0'::bigint NOT NULL,
    project_id text,
    title_source text,
    source_changed_seq bigint,
    latest_item_id text,
    latest_item_time text,
    latest_item_order_seq integer,
    latest_item_updated_seq bigint,
    latest_item_at text,
    kind text DEFAULT 'chat'::text NOT NULL,
    parent_external_session_id text
);


--
-- Name: session_source_change_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.session_source_change_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: session_source_change_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.session_source_change_seq OWNED BY public.sessions.source_changed_seq;


--
-- Name: task_sessions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.task_sessions (
    task_id text NOT NULL,
    session_id text NOT NULL,
    created_at text NOT NULL
);


--
-- Name: tasks; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.tasks (
    id text NOT NULL,
    user_id text NOT NULL,
    connector_id text NOT NULL,
    project_id text NOT NULL,
    runtime text NOT NULL,
    runtime_id text NOT NULL,
    title text NOT NULL,
    prompt text NOT NULL,
    priority text DEFAULT 'normal'::text NOT NULL,
    state text DEFAULT 'open'::text NOT NULL,
    created_at text NOT NULL,
    updated_at text NOT NULL,
    CONSTRAINT ck_tasks_priority CHECK ((priority = ANY (ARRAY['normal'::text, 'high'::text]))),
    CONSTRAINT ck_tasks_state CHECK ((state = ANY (ARRAY['open'::text, 'done'::text, 'archived'::text])))
);


--
-- Name: timeline_items; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.timeline_items (
    session_id text NOT NULL,
    id text NOT NULL,
    type text NOT NULL,
    status text NOT NULL,
    role text,
    order_seq integer NOT NULL,
    updated_seq bigint NOT NULL,
    item_time text,
    payload_json text NOT NULL
);


--
-- Name: usage_events; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.usage_events (
    id text NOT NULL,
    occurred_at text NOT NULL,
    hour_bucket text NOT NULL,
    event_type text NOT NULL,
    user_id text,
    connector_id text,
    session_id text,
    runtime_type text,
    runtime_id text,
    device_os text,
    outcome text,
    duration_ms integer,
    dedupe_key text
);


--
-- Name: usage_hourly_connectors; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.usage_hourly_connectors (
    hour_bucket text NOT NULL,
    connector_id text NOT NULL,
    device_os text
);


--
-- Name: usage_hourly_counts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.usage_hourly_counts (
    hour_bucket text NOT NULL,
    event_type text NOT NULL,
    runtime_type text DEFAULT ''::text NOT NULL,
    outcome text DEFAULT ''::text NOT NULL,
    count bigint NOT NULL,
    duration_sum bigint NOT NULL
);


--
-- Name: usage_hourly_runtime_sessions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.usage_hourly_runtime_sessions (
    hour_bucket text NOT NULL,
    runtime_type text NOT NULL,
    session_id text NOT NULL
);


--
-- Name: usage_hourly_runtime_users; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.usage_hourly_runtime_users (
    hour_bucket text NOT NULL,
    runtime_type text NOT NULL,
    user_id text NOT NULL
);


--
-- Name: usage_hourly_sessions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.usage_hourly_sessions (
    hour_bucket text NOT NULL,
    session_id text NOT NULL,
    messages bigint NOT NULL,
    views bigint NOT NULL
);


--
-- Name: usage_hourly_users; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.usage_hourly_users (
    hour_bucket text NOT NULL,
    user_id text NOT NULL,
    messages bigint NOT NULL
);


--
-- Name: usage_inventory_snapshots; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.usage_inventory_snapshots (
    snapshot_date text NOT NULL,
    metric_key text NOT NULL,
    dimension text DEFAULT ''::text NOT NULL,
    value double precision NOT NULL,
    computed_at text NOT NULL
);


--
-- Name: users; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.users (
    id text NOT NULL,
    password_hash text NOT NULL,
    role text DEFAULT 'member'::text NOT NULL,
    disabled integer DEFAULT 0 NOT NULL,
    avatar text,
    created_at text NOT NULL,
    updated_at text NOT NULL,
    email text,
    email_verified_at text,
    display_name text DEFAULT ''::text NOT NULL
);


--
-- Name: sessions source_changed_seq; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sessions ALTER COLUMN source_changed_seq SET DEFAULT nextval('public.session_source_change_seq'::regclass);


--
-- Name: alembic_version alembic_version_pkc; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.alembic_version
    ADD CONSTRAINT alembic_version_pkc PRIMARY KEY (version_num);


--
-- Name: _deprecated_app_releases app_releases_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public._deprecated_app_releases
    ADD CONSTRAINT app_releases_pkey PRIMARY KEY (platform, version_code);


--
-- Name: connector_protocol_capabilities connector_protocol_capabilities_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.connector_protocol_capabilities
    ADD CONSTRAINT connector_protocol_capabilities_pkey PRIMARY KEY (connector_id);


--
-- Name: connector_runtime_catalogs connector_runtime_catalogs_v2_14_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.connector_runtime_catalogs
    ADD CONSTRAINT connector_runtime_catalogs_v2_14_pkey PRIMARY KEY (connector_id, runtime_id, catalog_type);


--
-- Name: connector_runtime_types connector_runtime_types_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.connector_runtime_types
    ADD CONSTRAINT connector_runtime_types_pkey PRIMARY KEY (connector_id, runtime_type);


--
-- Name: connector_terminal_roots connector_terminal_roots_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.connector_terminal_roots
    ADD CONSTRAINT connector_terminal_roots_pkey PRIMARY KEY (connector_id, terminal_id);


--
-- Name: connectors connectors_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.connectors
    ADD CONSTRAINT connectors_pkey PRIMARY KEY (id);


--
-- Name: device_runtimes device_runtimes_v2_14_connector_id_name_key_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.device_runtimes
    ADD CONSTRAINT device_runtimes_v2_14_connector_id_name_key_key UNIQUE (connector_id, name_key);


--
-- Name: device_runtimes device_runtimes_v2_14_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.device_runtimes
    ADD CONSTRAINT device_runtimes_v2_14_pkey PRIMARY KEY (connector_id, runtime_id);


--
-- Name: email_verification_codes email_verification_codes_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.email_verification_codes
    ADD CONSTRAINT email_verification_codes_pkey PRIMARY KEY (scope);


--
-- Name: email_verification_limits email_verification_limits_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.email_verification_limits
    ADD CONSTRAINT email_verification_limits_pkey PRIMARY KEY (key);


--
-- Name: fs_preview_tokens fs_preview_tokens_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.fs_preview_tokens
    ADD CONSTRAINT fs_preview_tokens_pkey PRIMARY KEY (token_hash);


--
-- Name: goal_event_outbox goal_event_outbox_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.goal_event_outbox
    ADD CONSTRAINT goal_event_outbox_pkey PRIMARY KEY (event_id);


--
-- Name: goal_event_outbox goal_event_outbox_session_id_state_revision_kind_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.goal_event_outbox
    ADD CONSTRAINT goal_event_outbox_session_id_state_revision_kind_key UNIQUE (session_id, state_revision, kind);


--
-- Name: goal_operations goal_operations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.goal_operations
    ADD CONSTRAINT goal_operations_pkey PRIMARY KEY (session_id, operation_id);


--
-- Name: instance_settings instance_settings_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.instance_settings
    ADD CONSTRAINT instance_settings_pkey PRIMARY KEY (key);


--
-- Name: legacy_import_archive legacy_import_archive_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legacy_import_archive
    ADD CONSTRAINT legacy_import_archive_pkey PRIMARY KEY (source_table, row_key);


--
-- Name: mobile_login_tokens mobile_login_tokens_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mobile_login_tokens
    ADD CONSTRAINT mobile_login_tokens_pkey PRIMARY KEY (token_hash);


--
-- Name: model_usage_channels model_usage_channels_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_channels
    ADD CONSTRAINT model_usage_channels_pkey PRIMARY KEY (user_id, key);


--
-- Name: model_usage_display model_usage_display_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_display
    ADD CONSTRAINT model_usage_display_pkey PRIMARY KEY (user_id);


--
-- Name: model_usage_groups model_usage_groups_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_groups
    ADD CONSTRAINT model_usage_groups_pkey PRIMARY KEY (user_id, key);


--
-- Name: model_usage_prices model_usage_prices_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_prices
    ADD CONSTRAINT model_usage_prices_pkey PRIMARY KEY (id);


--
-- Name: model_usage_rates model_usage_rates_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_rates
    ADD CONSTRAINT model_usage_rates_pkey PRIMARY KEY (source_day);


--
-- Name: model_usage_records model_usage_records_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_records
    ADD CONSTRAINT model_usage_records_pkey PRIMARY KEY (user_id, tool, origin, event_id);


--
-- Name: oauth_accounts oauth_accounts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_accounts
    ADD CONSTRAINT oauth_accounts_pkey PRIMARY KEY (provider, subject);


--
-- Name: oauth_authorization_codes oauth_authorization_codes_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_authorization_codes
    ADD CONSTRAINT oauth_authorization_codes_pkey PRIMARY KEY (code_hash);


--
-- Name: oauth_clients oauth_clients_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_clients
    ADD CONSTRAINT oauth_clients_pkey PRIMARY KEY (id);


--
-- Name: pairing_codes pairing_codes_code_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.pairing_codes
    ADD CONSTRAINT pairing_codes_code_key UNIQUE (code);


--
-- Name: pairing_codes pairing_codes_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.pairing_codes
    ADD CONSTRAINT pairing_codes_pkey PRIMARY KEY (id);


--
-- Name: plan_documents plan_documents_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plan_documents
    ADD CONSTRAINT plan_documents_pkey PRIMARY KEY (session_id, plan_id, revision);


--
-- Name: planning_creations planning_creations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.planning_creations
    ADD CONSTRAINT planning_creations_pkey PRIMARY KEY (connector_id, runtime_id, operation_id);


--
-- Name: planning_operations planning_operations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.planning_operations
    ADD CONSTRAINT planning_operations_pkey PRIMARY KEY (session_id, operation_id);


--
-- Name: projects projects_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.projects
    ADD CONSTRAINT projects_pkey PRIMARY KEY (id);


--
-- Name: retired_device_runtimes retired_device_runtimes_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retired_device_runtimes
    ADD CONSTRAINT retired_device_runtimes_pkey PRIMARY KEY (connector_id, runtime_id);


--
-- Name: runtime_workflows runtime_workflows_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.runtime_workflows
    ADD CONSTRAINT runtime_workflows_pkey PRIMARY KEY (user_id, kind, id);


--
-- Name: session_active_runs session_active_runs_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_active_runs
    ADD CONSTRAINT session_active_runs_pkey PRIMARY KEY (session_id);


--
-- Name: session_goal_state session_goal_state_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_goal_state
    ADD CONSTRAINT session_goal_state_pkey PRIMARY KEY (session_id);


--
-- Name: session_goals session_goals_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_goals
    ADD CONSTRAINT session_goals_pkey PRIMARY KEY (session_id, goal_id);


--
-- Name: session_inventory_scans session_inventory_scans_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_inventory_scans
    ADD CONSTRAINT session_inventory_scans_pkey PRIMARY KEY (connector_id, runtime, runtime_id);


--
-- Name: session_planning session_planning_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_planning
    ADD CONSTRAINT session_planning_pkey PRIMARY KEY (session_id);


--
-- Name: session_queue_state session_queue_state_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_queue_state
    ADD CONSTRAINT session_queue_state_pkey PRIMARY KEY (session_id);


--
-- Name: session_queued_messages session_queued_messages_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_queued_messages
    ADD CONSTRAINT session_queued_messages_pkey PRIMARY KEY (id);


--
-- Name: session_runtime_event_receipts session_runtime_event_receipts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_runtime_event_receipts
    ADD CONSTRAINT session_runtime_event_receipts_pkey PRIMARY KEY (session_id, source_event_id);


--
-- Name: session_shares session_shares_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_shares
    ADD CONSTRAINT session_shares_pkey PRIMARY KEY (id);


--
-- Name: sessions sessions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sessions
    ADD CONSTRAINT sessions_pkey PRIMARY KEY (id);


--
-- Name: task_sessions task_sessions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.task_sessions
    ADD CONSTRAINT task_sessions_pkey PRIMARY KEY (task_id, session_id);


--
-- Name: tasks tasks_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.tasks
    ADD CONSTRAINT tasks_pkey PRIMARY KEY (id);


--
-- Name: timeline_items timeline_items_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.timeline_items
    ADD CONSTRAINT timeline_items_pkey PRIMARY KEY (session_id, id);


--
-- Name: projects uq_projects_user_connector_workspace; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.projects
    ADD CONSTRAINT uq_projects_user_connector_workspace UNIQUE (user_id, connector_id, workspace_key);


--
-- Name: projects uq_projects_user_name; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.projects
    ADD CONSTRAINT uq_projects_user_name UNIQUE (user_id, name);


--
-- Name: session_queued_messages uq_session_queued_messages_client_message; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_queued_messages
    ADD CONSTRAINT uq_session_queued_messages_client_message UNIQUE (session_id, client_message_id);


--
-- Name: usage_events uq_usage_events_dedupe_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_events
    ADD CONSTRAINT uq_usage_events_dedupe_key UNIQUE (dedupe_key);


--
-- Name: usage_events usage_events_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_events
    ADD CONSTRAINT usage_events_pkey PRIMARY KEY (id);


--
-- Name: usage_hourly_connectors usage_hourly_connectors_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_hourly_connectors
    ADD CONSTRAINT usage_hourly_connectors_pkey PRIMARY KEY (hour_bucket, connector_id);


--
-- Name: usage_hourly_counts usage_hourly_counts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_hourly_counts
    ADD CONSTRAINT usage_hourly_counts_pkey PRIMARY KEY (hour_bucket, event_type, runtime_type, outcome);


--
-- Name: usage_hourly_runtime_sessions usage_hourly_runtime_sessions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_hourly_runtime_sessions
    ADD CONSTRAINT usage_hourly_runtime_sessions_pkey PRIMARY KEY (hour_bucket, runtime_type, session_id);


--
-- Name: usage_hourly_runtime_users usage_hourly_runtime_users_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_hourly_runtime_users
    ADD CONSTRAINT usage_hourly_runtime_users_pkey PRIMARY KEY (hour_bucket, runtime_type, user_id);


--
-- Name: usage_hourly_sessions usage_hourly_sessions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_hourly_sessions
    ADD CONSTRAINT usage_hourly_sessions_pkey PRIMARY KEY (hour_bucket, session_id);


--
-- Name: usage_hourly_users usage_hourly_users_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_hourly_users
    ADD CONSTRAINT usage_hourly_users_pkey PRIMARY KEY (hour_bucket, user_id);


--
-- Name: usage_inventory_snapshots usage_inventory_snapshots_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_inventory_snapshots
    ADD CONSTRAINT usage_inventory_snapshots_pkey PRIMARY KEY (snapshot_date, metric_key, dimension);


--
-- Name: users users_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.users
    ADD CONSTRAINT users_pkey PRIMARY KEY (id);


--
-- Name: idx_connector_terminal_roots_session; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_connector_terminal_roots_session ON public.connector_terminal_roots USING btree (connector_id, session_id);


--
-- Name: idx_connectors_user_revoked; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_connectors_user_revoked ON public.connectors USING btree (user_id, revoked);


--
-- Name: idx_email_codes_sent_at; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_email_codes_sent_at ON public.email_verification_codes USING btree (sent_at);


--
-- Name: idx_email_limits_window; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_email_limits_window ON public.email_verification_limits USING btree (window_start);


--
-- Name: idx_model_usage_at; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_model_usage_at ON public.model_usage_records USING btree (user_id, occurred_at);


--
-- Name: idx_model_usage_model; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_model_usage_model ON public.model_usage_records USING btree (user_id, model, price_id);


--
-- Name: idx_model_usage_price_model; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX idx_model_usage_price_model ON public.model_usage_prices USING btree (user_id, model, effective_at);


--
-- Name: idx_model_usage_session; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_model_usage_session ON public.model_usage_records USING btree (user_id, tool, session_key, source_day, origin);


--
-- Name: idx_model_usage_source_day; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_model_usage_source_day ON public.model_usage_records USING btree (user_id, source_day);


--
-- Name: idx_oauth_accounts_user_id; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_oauth_accounts_user_id ON public.oauth_accounts USING btree (user_id);


--
-- Name: idx_projects_connector_workspace; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_projects_connector_workspace ON public.projects USING btree (connector_id, workspace_key);


--
-- Name: idx_projects_user_pinned_updated; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_projects_user_pinned_updated ON public.projects USING btree (user_id, pinned, pinned_at, updated_at);


--
-- Name: idx_session_queued_messages_session_position; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_session_queued_messages_session_position ON public.session_queued_messages USING btree (session_id, "position");


--
-- Name: idx_session_shares_session_created; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_session_shares_session_created ON public.session_shares USING btree (session_id, created_at);


--
-- Name: idx_session_shares_user_created; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_session_shares_user_created ON public.session_shares USING btree (user_id, created_at);


--
-- Name: idx_sessions_connector_runtime_external; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_sessions_connector_runtime_external ON public.sessions USING btree (connector_id, runtime_id, external_session_id) WHERE (external_session_id IS NOT NULL);


--
-- Name: idx_sessions_connector_runtime_source_state; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_sessions_connector_runtime_source_state ON public.sessions USING btree (connector_id, runtime, source_state);


--
-- Name: idx_sessions_project_archived_sort; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_sessions_project_archived_sort ON public.sessions USING btree (project_id, archived, pinned, sort_at);


--
-- Name: idx_task_sessions_session; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_task_sessions_session ON public.task_sessions USING btree (session_id);


--
-- Name: idx_tasks_user_state_updated; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_tasks_user_state_updated ON public.tasks USING btree (user_id, state, updated_at);


--
-- Name: idx_timeline_items_session_latest; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_timeline_items_session_latest ON public.timeline_items USING btree (session_id, COALESCE(item_time, ''::text) DESC, order_seq DESC, updated_seq DESC);


--
-- Name: idx_timeline_items_session_order_seq; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_timeline_items_session_order_seq ON public.timeline_items USING btree (session_id, order_seq);


--
-- Name: idx_timeline_items_session_updated_seq; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_timeline_items_session_updated_seq ON public.timeline_items USING btree (session_id, updated_seq);


--
-- Name: idx_usage_events_hour; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_usage_events_hour ON public.usage_events USING btree (hour_bucket);


--
-- Name: idx_usage_events_session_time; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_usage_events_session_time ON public.usage_events USING btree (session_id, occurred_at);


--
-- Name: idx_usage_events_type_hour; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_usage_events_type_hour ON public.usage_events USING btree (event_type, hour_bucket);


--
-- Name: idx_usage_events_user_hour; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_usage_events_user_hour ON public.usage_events USING btree (user_id, hour_bucket);


--
-- Name: idx_users_email; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX idx_users_email ON public.users USING btree (email);


--
-- Name: ix_goal_history; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX ix_goal_history ON public.session_goals USING btree (session_id, created_at, goal_id);


--
-- Name: ix_goal_operations_pending; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX ix_goal_operations_pending ON public.goal_operations USING btree (session_id, created_at) WHERE (state = ANY (ARRAY['reserved'::text, 'dispatched'::text, 'unknown'::text]));


--
-- Name: ix_goal_outbox_pending; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX ix_goal_outbox_pending ON public.goal_event_outbox USING btree (next_attempt_at, created_at) WHERE (delivered_at IS NULL);


--
-- Name: ux_goal_current; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX ux_goal_current ON public.session_goals USING btree (session_id) WHERE (ended_at IS NULL);


--
-- Name: connector_protocol_capabilities connector_protocol_capabilities_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.connector_protocol_capabilities
    ADD CONSTRAINT connector_protocol_capabilities_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: connector_runtime_catalogs connector_runtime_catalogs_v2_14_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.connector_runtime_catalogs
    ADD CONSTRAINT connector_runtime_catalogs_v2_14_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: connector_runtime_types connector_runtime_types_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.connector_runtime_types
    ADD CONSTRAINT connector_runtime_types_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: connector_terminal_roots connector_terminal_roots_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.connector_terminal_roots
    ADD CONSTRAINT connector_terminal_roots_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: device_runtimes device_runtimes_v2_14_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.device_runtimes
    ADD CONSTRAINT device_runtimes_v2_14_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: device_runtimes device_runtimes_v2_14_connector_id_runtime_type_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.device_runtimes
    ADD CONSTRAINT device_runtimes_v2_14_connector_id_runtime_type_fkey FOREIGN KEY (connector_id, runtime_type) REFERENCES public.connector_runtime_types(connector_id, runtime_type) ON DELETE CASCADE;


--
-- Name: sessions fk_sessions_project_id_projects; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sessions
    ADD CONSTRAINT fk_sessions_project_id_projects FOREIGN KEY (project_id) REFERENCES public.projects(id) ON DELETE RESTRICT;


--
-- Name: fs_preview_tokens fs_preview_tokens_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.fs_preview_tokens
    ADD CONSTRAINT fs_preview_tokens_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: fs_preview_tokens fs_preview_tokens_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.fs_preview_tokens
    ADD CONSTRAINT fs_preview_tokens_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: goal_event_outbox goal_event_outbox_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.goal_event_outbox
    ADD CONSTRAINT goal_event_outbox_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: goal_operations goal_operations_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.goal_operations
    ADD CONSTRAINT goal_operations_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: mobile_login_tokens mobile_login_tokens_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mobile_login_tokens
    ADD CONSTRAINT mobile_login_tokens_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: model_usage_channels model_usage_channels_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_channels
    ADD CONSTRAINT model_usage_channels_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: model_usage_display model_usage_display_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_display
    ADD CONSTRAINT model_usage_display_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: model_usage_groups model_usage_groups_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_groups
    ADD CONSTRAINT model_usage_groups_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: model_usage_prices model_usage_prices_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_prices
    ADD CONSTRAINT model_usage_prices_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: model_usage_records model_usage_records_price_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_records
    ADD CONSTRAINT model_usage_records_price_id_fkey FOREIGN KEY (price_id) REFERENCES public.model_usage_prices(id) ON DELETE CASCADE;


--
-- Name: model_usage_records model_usage_records_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_usage_records
    ADD CONSTRAINT model_usage_records_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: oauth_accounts oauth_accounts_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_accounts
    ADD CONSTRAINT oauth_accounts_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: oauth_authorization_codes oauth_authorization_codes_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_authorization_codes
    ADD CONSTRAINT oauth_authorization_codes_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: plan_documents plan_documents_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plan_documents
    ADD CONSTRAINT plan_documents_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: planning_creations planning_creations_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.planning_creations
    ADD CONSTRAINT planning_creations_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: planning_operations planning_operations_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.planning_operations
    ADD CONSTRAINT planning_operations_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: projects projects_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.projects
    ADD CONSTRAINT projects_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: projects projects_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.projects
    ADD CONSTRAINT projects_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: retired_device_runtimes retired_device_runtimes_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retired_device_runtimes
    ADD CONSTRAINT retired_device_runtimes_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: runtime_workflows runtime_workflows_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.runtime_workflows
    ADD CONSTRAINT runtime_workflows_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: runtime_workflows runtime_workflows_project_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.runtime_workflows
    ADD CONSTRAINT runtime_workflows_project_id_fkey FOREIGN KEY (project_id) REFERENCES public.projects(id) ON DELETE CASCADE;


--
-- Name: session_active_runs session_active_runs_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_active_runs
    ADD CONSTRAINT session_active_runs_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: session_goal_state session_goal_state_session_id_current_goal_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_goal_state
    ADD CONSTRAINT session_goal_state_session_id_current_goal_id_fkey FOREIGN KEY (session_id, current_goal_id) REFERENCES public.session_goals(session_id, goal_id);


--
-- Name: session_goal_state session_goal_state_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_goal_state
    ADD CONSTRAINT session_goal_state_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: session_goal_state session_goal_state_session_id_last_outcome_goal_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_goal_state
    ADD CONSTRAINT session_goal_state_session_id_last_outcome_goal_id_fkey FOREIGN KEY (session_id, last_outcome_goal_id) REFERENCES public.session_goals(session_id, goal_id);


--
-- Name: session_goals session_goals_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_goals
    ADD CONSTRAINT session_goals_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: session_inventory_scans session_inventory_scans_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_inventory_scans
    ADD CONSTRAINT session_inventory_scans_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: session_planning session_planning_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_planning
    ADD CONSTRAINT session_planning_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: session_queue_state session_queue_state_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_queue_state
    ADD CONSTRAINT session_queue_state_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: session_queued_messages session_queued_messages_created_by_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_queued_messages
    ADD CONSTRAINT session_queued_messages_created_by_fkey FOREIGN KEY (created_by) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: session_queued_messages session_queued_messages_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_queued_messages
    ADD CONSTRAINT session_queued_messages_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: session_runtime_event_receipts session_runtime_event_receipts_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_runtime_event_receipts
    ADD CONSTRAINT session_runtime_event_receipts_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: session_shares session_shares_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_shares
    ADD CONSTRAINT session_shares_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: session_shares session_shares_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.session_shares
    ADD CONSTRAINT session_shares_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: sessions sessions_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sessions
    ADD CONSTRAINT sessions_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id);


--
-- Name: task_sessions task_sessions_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.task_sessions
    ADD CONSTRAINT task_sessions_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: task_sessions task_sessions_task_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.task_sessions
    ADD CONSTRAINT task_sessions_task_id_fkey FOREIGN KEY (task_id) REFERENCES public.tasks(id) ON DELETE CASCADE;


--
-- Name: tasks tasks_connector_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.tasks
    ADD CONSTRAINT tasks_connector_id_fkey FOREIGN KEY (connector_id) REFERENCES public.connectors(id) ON DELETE CASCADE;


--
-- Name: tasks tasks_project_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.tasks
    ADD CONSTRAINT tasks_project_id_fkey FOREIGN KEY (project_id) REFERENCES public.projects(id) ON DELETE CASCADE;


--
-- Name: tasks tasks_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.tasks
    ADD CONSTRAINT tasks_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: timeline_items timeline_items_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.timeline_items
    ADD CONSTRAINT timeline_items_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.sessions(id) ON DELETE CASCADE;


--
-- Name: usage_events usage_events_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_events
    ADD CONSTRAINT usage_events_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: usage_hourly_runtime_users usage_hourly_runtime_users_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_hourly_runtime_users
    ADD CONSTRAINT usage_hourly_runtime_users_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: usage_hourly_users usage_hourly_users_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.usage_hourly_users
    ADD CONSTRAINT usage_hourly_users_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- PostgreSQL database dump complete
--

-- Rust-created databases record the legacy baseline revision so Python
-- tooling and compatibility checks can still read the same version.
INSERT INTO public.alembic_version (version_num) VALUES ('v2_64');
