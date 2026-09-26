-- Network-enabled user for host-side access (tests, Excel, future ROLAP server).
-- Recent ClickHouse images restrict the passwordless `default` user to
-- localhost, so host connections (via Docker NAT) need their own user.
-- Idempotent: safe to re-run on existing databases.
CREATE USER IF NOT EXISTS rolap IDENTIFIED WITH plaintext_password BY 'rolap' HOST ANY;
GRANT SELECT, SHOW TABLES, SHOW DATABASES ON foodmart.* TO rolap;
