#!/usr/bin/env bash
# Install rolap-server into a WSL distribution the way docs/DEPLOYMENT.md
# section 3 prescribes for a Linux host, so the guide can be exercised for real
# instead of read.
#
# Run from Windows as root inside the distribution:
#
#   wsl -d ubuntu26 -u root -- bash /mnt/f/MyProjects/ROLAP/scripts/install-rolap-wsl.sh
#
# Prerequisite: a Linux debug binary at $BINARY. Build it once with
#
#   wsl -d ubuntu26 -u root -- env \
#       PATH=/root/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:/usr/bin:/bin \
#       CARGO_TARGET_DIR=/root/rolap-target bash -c \
#       'cd /mnt/f/MyProjects/ROLAP && cargo build -p rolap-server -j 6'
#
# Name the toolchain's own bin directory, not /root/.cargo/bin: the rustup
# *shims* re-resolve rust-toolchain.toml (components rustfmt + clippy) on every
# invocation and failed here with "the 'cargo' binary ... is not applicable to
# the toolchain" even after a clean reinstall, while the real binaries work.
# Cargo also wants the crates.io cache: copying the Windows one
# (/mnt/c/Users/<you>/.cargo/registry/{cache,index} into the same path under
# /root) avoids re-downloading some 300 MB over a slow link. rustup itself has
# no such shortcut.
#
# Idempotent: re-running after a rebuild replaces the binary, the config and the
# certificate and leaves the service state alone. Everything it writes is named
# in DEPLOYMENT.md section 2, and nothing it writes is a secret except
# /etc/rolap/rolap.env (0600, rolap:rolap).
#
# Overridable: REPO, BINARY, PORT, SAN_IP (defaults to this host's first
# address), USERNAME, PASSWORD.
set -euo pipefail

REPO=${REPO:-/mnt/f/MyProjects/ROLAP}
BINARY=${BINARY:-/root/rolap-target/debug/rolap-server}
PORT=${PORT:-8443}
USERNAME=${USERNAME:-studio}
PASSWORD=${PASSWORD:-s3cret}
SAN_IP=${SAN_IP:-$(hostname -I | awk '{print $1}')}

if [ ! -x "$BINARY" ]; then
    echo "install: no binary at $BINARY - build it first (see this file's header)" >&2
    exit 1
fi
if ! command -v systemctl >/dev/null 2>&1 || [ "$(ps -p 1 -o comm=)" != "systemd" ]; then
    echo "install: this distribution does not boot systemd; enable it in /etc/wsl.conf ([boot] systemd=true)" >&2
    exit 1
fi

# 3.1 service account and directories
id rolap >/dev/null 2>&1 || useradd --system --home /var/lib/rolap --shell /usr/sbin/nologin rolap
install -d -o rolap -g rolap /var/lib/rolap /var/log/rolap /etc/rolap /etc/rolap/tls

# 3.2 binary and configuration
install -m 0755 "$BINARY" /usr/local/bin/rolap-server
install -m 0644 "$REPO/packaging/rolap-server.service" /etc/systemd/system/rolap-server.service
install -m 0644 "$REPO/packaging/rolap.toml.example" /etc/rolap/rolap.toml

# The example is loopback + no TLS. This install is reachable from another host
# (Windows is the manager), so the bind policy requires a certificate - the same
# two edits DEPLOYMENT.md tells an operator to make.
sed -i "s|^bind = .*|bind = \"0.0.0.0:$PORT\"|" /etc/rolap/rolap.toml
sed -i 's|^# tls_cert = .*|tls_cert = "/etc/rolap/tls/cert.pem"|' /etc/rolap/rolap.toml
sed -i 's|^# tls_key = .*|tls_key = "/etc/rolap/tls/key.pem"|' /etc/rolap/rolap.toml
chown rolap:rolap /etc/rolap/rolap.toml

# 3.3 the semantic model at the absolute path the config names
install -m 0640 -o rolap -g rolap "$REPO/schemas/examples/foodmart_cube.yaml" /etc/rolap/schema.yaml

# TLS. A self-signed certificate is right for a test host and wrong for a
# deployment; DEPLOYMENT.md section 5 covers the CA and reverse-proxy cases.
# The SAN must name every address a client dials, including this host's WSL
# address, or verification fails for a reason unrelated to the server.
openssl req -x509 -newkey rsa:2048 -sha256 -days 30 -nodes \
    -keyout /etc/rolap/tls/key.pem -out /etc/rolap/tls/cert.pem \
    -subj "/CN=rolap-wsl" \
    -addext "subjectAltName=DNS:localhost,IP:127.0.0.1,IP:$SAN_IP" >/dev/null 2>&1
chown -R rolap:rolap /etc/rolap/tls
chmod 0640 /etc/rolap/tls/key.pem /etc/rolap/tls/cert.pem

# 3.4 the service environment. chmod 0600: it holds two credentials.
cat > /etc/rolap/rolap.env <<ENV
ROLAP_USERNAME=$USERNAME
ROLAP_PASSWORD=$PASSWORD
ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000
ENV
chown rolap:rolap /etc/rolap/rolap.env
chmod 0600 /etc/rolap/rolap.env

# 3.5 prove it, then enable it. check-config runs as the service user here, so
# a file this user cannot read is caught now rather than by ExecStartPre later.
# Load the env file first: check-config reads the process environment, not the
# unit's EnvironmentFile, so a bare run always warns that the credentials are
# missing. --preserve-env passes them as environment (never as argv, so they do
# not appear in `ps`).
set -a
. /etc/rolap/rolap.env
set +a
sudo -u rolap --preserve-env=ROLAP_USERNAME,ROLAP_PASSWORD,ROLAP_CLICKHOUSE_ENDPOINT \
    /usr/local/bin/rolap-server check-config --config /etc/rolap/rolap.toml
systemctl daemon-reload
systemctl enable rolap-server >/dev/null
systemctl restart rolap-server

echo "install: rolap-server on https://$SAN_IP:$PORT (cert /etc/rolap/tls/cert.pem)"
