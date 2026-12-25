-- Identity of the run that currently owns a session's active execution.
ALTER TABLE public.session_active_runs
    ADD COLUMN IF NOT EXISTS run_id text;

CREATE INDEX IF NOT EXISTS session_active_runs_run_id
    ON public.session_active_runs (run_id)
    WHERE run_id IS NOT NULL;
