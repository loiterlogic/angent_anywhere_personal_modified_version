-- Connector-imported sessions created after the Rust server took over were
-- written without workspace project adoption, so they stayed invisible in
-- project-scoped session lists. Backfill project_id from cwd, creating the
-- workspace project when it does not exist yet.
DO $$
DECLARE
    rec RECORD;
    v_cleaned text;
    v_key text;
    v_project_id text;
    v_base text;
    v_candidate text;
    v_ending text;
    v_suffix integer;
    v_now text;
    v_parts text[];
    v_idx integer;
    v_skip boolean;
    v_is_windows boolean;
BEGIN
    FOR rec IN
        SELECT DISTINCT s.connector_id, s.cwd, c.user_id, c.device_os
        FROM sessions s
        JOIN connectors c ON c.id = s.connector_id AND c.revoked = 0
        WHERE s.project_id IS NULL
          AND s.cwd IS NOT NULL
          AND btrim(s.cwd) <> ''
    LOOP
        v_cleaned := btrim(rec.cwd);
        v_is_windows := rec.device_os = 'windows'
            OR (length(v_cleaned) >= 3
                AND substr(v_cleaned, 2, 1) = ':'
                AND substr(v_cleaned, 3, 1) IN ('/', chr(92)))
            OR left(v_cleaned, 2) = repeat(chr(92), 2);
        IF v_is_windows THEN
            v_key := lower(replace(v_cleaned, chr(92), '/'));
        ELSE
            v_cleaned := regexp_replace(v_cleaned, '/+', '/', 'g');
            IF length(v_cleaned) > 1 THEN
                v_cleaned := rtrim(v_cleaned, '/');
            END IF;
            v_key := v_cleaned;
        END IF;

        v_parts := string_to_array(replace(v_cleaned, chr(92), '/'), '/');
        v_skip := false;
        FOR v_idx IN 1 .. COALESCE(array_length(v_parts, 1), 0) LOOP
            IF lower(v_parts[v_idx]) IN ('.agentary', '.agent-server') THEN
                v_skip := true;
            END IF;
            IF lower(v_parts[v_idx]) = 'agentary'
               AND v_idx > 1
               AND lower(v_parts[v_idx - 1]) IN ('appdata', 'localappdata', 'roaming', 'local')
            THEN
                v_skip := true;
            END IF;
        END LOOP;
        IF v_skip THEN
            CONTINUE;
        END IF;

        SELECT p.id INTO v_project_id
        FROM projects p
        WHERE p.user_id = rec.user_id
          AND p.connector_id = rec.connector_id
          AND p.workspace_key = v_key
        ORDER BY p.created_at ASC, p.id ASC
        LIMIT 1;

        IF v_project_id IS NULL THEN
            v_base := v_parts[COALESCE(array_length(v_parts, 1), 1)];
            IF v_base IS NULL OR v_base = '' THEN
                v_base := 'Workspace';
            END IF;
            v_base := left(v_base, 255);
            v_candidate := v_base;
            v_suffix := 1;
            WHILE EXISTS (
                SELECT 1 FROM projects p
                WHERE p.user_id = rec.user_id AND p.name = v_candidate
            ) LOOP
                v_ending := ' (' || v_suffix || ')';
                v_candidate := left(v_base, 255 - char_length(v_ending)) || v_ending;
                v_suffix := v_suffix + 1;
            END LOOP;
            v_project_id := 'proj_' || substr(
                md5(random()::text || clock_timestamp()::text || rec.connector_id || rec.cwd),
                1,
                20
            );
            v_now := to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"');
            INSERT INTO projects (
                id, user_id, connector_id, name, workspace_path,
                workspace_key, manually_created, pinned, created_at, updated_at
            ) VALUES (
                v_project_id, rec.user_id, rec.connector_id, v_candidate, v_cleaned,
                v_key, FALSE, 0, v_now, v_now
            );
        END IF;

        UPDATE sessions s
        SET project_id = v_project_id, cwd = v_cleaned
        WHERE s.connector_id = rec.connector_id
          AND s.project_id IS NULL
          AND s.cwd = rec.cwd;
    END LOOP;
END $$;
