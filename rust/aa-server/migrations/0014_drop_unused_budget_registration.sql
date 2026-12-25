-- P3 cleanup: drop schema that has no read or write path left in the Server.
--
-- Both tables were removed from the API surface earlier:
--   * `usage_budgets` was created by 0002_v3_experience and backed the
--     `/usage/budget` endpoints, which were removed in the P0 cleanup. No
--     Server, Android or desktop code references it.
--   * `instance_settings` held the old `registration_open` switch. P1 made
--     `/auth/register` always closed once a user exists; the key is never read
--     or written by any route, repo or client.
--
-- Everything else (users, user_id ownership, foreign keys, goal/planning/
-- workflow projections, usage facts and prices) is untouched.
DROP TABLE IF EXISTS public.usage_budgets;
DROP TABLE IF EXISTS public.instance_settings;
