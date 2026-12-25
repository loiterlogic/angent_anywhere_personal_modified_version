-- Durable receipts for ordinary runtime message send / steer requests.
--
-- The Server records a pending lease before dispatching to the Connector and
-- keeps the first accepted response so a retried request with the same
-- clientMessageId replays it instead of starting another turn. Definitive
-- rejections delete the row and may be retried; uncertain outcomes stay
-- pending until the lease expires and are re-dispatched (the Connector's own
-- operation ledger deduplicates repeated executions).
CREATE TABLE IF NOT EXISTS public.session_message_operations (
    session_id text NOT NULL REFERENCES public.sessions(id) ON DELETE CASCADE,
    client_message_id text NOT NULL,
    method text NOT NULL,
    request_hash text NOT NULL,
    state text NOT NULL,
    owner_token text,
    lease_until bigint DEFAULT 0 NOT NULL,
    status_code integer,
    response_json text,
    created_at text NOT NULL,
    updated_at text NOT NULL,
    PRIMARY KEY (session_id, client_message_id)
);

CREATE INDEX IF NOT EXISTS session_message_operations_lease_idx
    ON public.session_message_operations (lease_until)
    WHERE state = 'pending';