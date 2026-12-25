CREATE TABLE accounts (
    id bigint PRIMARY KEY,
    parent_id bigint REFERENCES accounts,
    balance numeric(12, 2) DEFAULT 0 NOT NULL,
    updated_at timestamptz DEFAULT now() NOT NULL,
    expires_at timestamptz DEFAULT now() + interval '30 days'
);

-- Moves money between two accounts.
CREATE OR REPLACE FUNCTION transfer(source_id bigint, target_id bigint, amount numeric)
RETURNS boolean
LANGUAGE plpgsql SECURITY DEFINER
SET search_path TO 'public'
AS $$
DECLARE
    available numeric := 0;
    source_row accounts%ROWTYPE;
BEGIN
    SELECT * INTO STRICT source_row FROM accounts WHERE id = source_id;
    available := source_row.balance;
    IF available < amount THEN
        RAISE EXCEPTION 'balance % is too low', available USING ERRCODE = 'P0001';
    ELSIF amount = 0 THEN
        RETURN false;
    ELSE
        UPDATE accounts SET balance = balance - amount WHERE id = source_id;
        UPDATE accounts SET balance = balance + amount WHERE id = target_id;
    END IF;
    PERFORM record_transfer(source_id, target_id, amount);
    RETURN true;
EXCEPTION
    WHEN no_data_found OR too_many_rows THEN
        RAISE NOTICE 'account % is not usable', source_id;
        RETURN false;
    WHEN OTHERS THEN
        RAISE;
END;
$$;

CREATE FUNCTION expire_accounts(batch_size int, OUT expired int) LANGUAGE plpgsql AS $$
DECLARE
    account record;
BEGIN
    expired := 0;
    FOR account IN SELECT id FROM accounts WHERE expires_at < now() LOOP
        EXECUTE format('DELETE FROM %I WHERE id = $1', 'accounts') USING account.id;
        expired := expired + 1;
        EXIT WHEN expired >= batch_size;
    END LOOP;
    FOR attempt IN 1..3 LOOP
        CONTINUE WHEN attempt = 2;
        CALL refresh_totals(attempt);
    END LOOP;
END;
$$;

CREATE FUNCTION touch_account() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.updated_at := now();
    RETURN NEW;
END;
$$;

CREATE TRIGGER accounts_touch BEFORE UPDATE ON accounts
FOR EACH ROW EXECUTE FUNCTION touch_account();

CREATE FUNCTION score(value int) RETURNS int LANGUAGE plpython3u AS $$
if value > 10:
    return 10
return value
$$;

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_type WHERE typname = 'account_state') THEN
        CREATE TYPE account_state AS ENUM ('open', 'closed');
    END IF;
END
$$;
