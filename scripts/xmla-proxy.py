#!/usr/bin/env python
"""Logging XMLA proxy for comparing XMLA servers request by request.

XMLA clients such as MSOLAP are stateful: what they ask next depends on the
previous answer, so a failing connection cannot be understood from one response
in isolation. This proxy sits between the client and a server, records every
request/response pair to disk, and optionally answers one RequestType with a
captured body instead of forwarding it. That last part turns "which response
makes the client behave differently" into a single-variable experiment.

Examples
--------
Record a conversation against the eMondrian oracle:

    python scripts/xmla-proxy.py 8098 http://127.0.0.1:8080/emondrian/xmla %TEMP%\\prox-em

Record the same conversation against rolap-server (note: the proxy listens on
plain HTTP, so point the Data Source at http://127.0.0.1:8099/xmla and let the
proxy forward):

    python scripts/xmla-proxy.py 8099 http://127.0.0.1:8081/xmla %TEMP%\\prox-rolap

Then replay the *oracle's* answer to one request while keeping our server for
everything else -- here, only the rowsets MSOLAP needs are advertised:

    python scripts/xmla-proxy.py 8099 http://127.0.0.1:8081/xmla %TEMP%\\prox-bisect ^
        --sub-rt=DISCOVER_SCHEMA_ROWSETS --sub-file=%TEMP%\\em-011-response.xml ^
        --sub-drop-rows=DBSCHEMA_COLUMNS,DBSCHEMA_TABLES

Each request is written as NNN-request.xml (plus NNN-request-headers.txt) and
each answer as NNN-response.xml (plus NNN-response-headers.txt). A substituted
answer is marked by NNN-substituted.txt.

Why a proxy and not tcpdump: MSOLAP retries every request after a 401 challenge,
so a packet capture interleaves two copies of each call. Pairing request and
response by file number here is unambiguous, and the bodies stay readable.

Usage
-----
    python scripts/xmla-proxy.py <port> <target-url> <logdir> [options]

Options:
    --sub-rt=NAME            answer requests whose RequestType is NAME with
                             --sub-file instead of forwarding them
    --sub-file=PATH          the captured <DiscoverResponse> to replay
    --sub-keep-rows=A,B,..   keep only these <SchemaName> rows in the replay
    --sub-drop-rows=A,B,..   drop these <SchemaName> rows from the replay

--sub-keep-rows/--sub-drop-rows exist because MSOLAP's decision to continue is
driven by the *list of rowsets* a server advertises, so bisecting that list is
the fastest way to find the entry it insists on.
"""
import http.client
import os
import re
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit

PORT = int(sys.argv[1])
TARGET = urlsplit(sys.argv[2])
LOGDIR = sys.argv[3]

SUB_RT = None
SUB_BODY = None
KEEP_ROWS = set()
DROP_ROWS = set()

for arg in sys.argv[4:]:
    if arg.startswith("--sub-rt="):
        SUB_RT = arg.split("=", 1)[1]
    elif arg.startswith("--sub-file="):
        with open(arg.split("=", 1)[1], "rb") as _fh:
            SUB_BODY = _fh.read()
    elif arg.startswith("--sub-keep-rows="):
        KEEP_ROWS = set(arg.split("=", 1)[1].split(","))
    elif arg.startswith("--sub-drop-rows="):
        DROP_ROWS = set(arg.split("=", 1)[1].split(","))
    else:
        sys.exit(f"unknown argument: {arg}")

ROW_RE = re.compile(rb"<row>.*?</row>", re.S)
NAME_RE = re.compile(rb"<SchemaName>([^<]+)</SchemaName>")

if SUB_BODY is not None and (KEEP_ROWS or DROP_ROWS):
    rows = ROW_RE.findall(SUB_BODY)
    kept = []
    for row in rows:
        match = NAME_RE.search(row)
        name = match.group(1).decode() if match else ""
        if KEEP_ROWS and name not in KEEP_ROWS:
            continue
        if DROP_ROWS and name in DROP_ROWS:
            continue
        kept.append(row)
    SUB_BODY = ROW_RE.sub(b"", SUB_BODY).replace(
        b"</root>", b"".join(kept) + b"</root>"
    )
    print(f"substitution keeps {len(kept)} rows", flush=True)

os.makedirs(LOGDIR, exist_ok=True)
_counter = [0]
_lock = threading.Lock()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):  # the proxy's own access log is the files
        pass

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length)

        with _lock:
            _counter[0] += 1
            n = _counter[0]
        prefix = os.path.join(LOGDIR, f"{n:03d}")
        with open(prefix + "-request.xml", "wb") as fh:
            fh.write(body)
        with open(prefix + "-request-headers.txt", "w", encoding="utf-8") as fh:
            for key, value in self.headers.items():
                fh.write(f"{key}: {value}\n")

        if SUB_BODY is not None and f"RequestType>{SUB_RT}<".encode() in body:
            with open(prefix + "-substituted.txt", "w", encoding="utf-8") as fh:
                fh.write(f"answered {SUB_RT} with the captured body\n")
            self._reply(200, "OK", SUB_BODY)
            return

        conn = http.client.HTTPConnection(TARGET.hostname, TARGET.port, timeout=120)
        headers = {
            key: value
            for key, value in self.headers.items()
            if key.lower() not in ("host", "content-length", "connection")
        }
        headers["Content-Length"] = str(len(body))
        conn.request("POST", TARGET.path, body=body, headers=headers)
        resp = conn.getresponse()
        payload = resp.read()
        conn.close()

        with open(prefix + "-response.xml", "wb") as fh:
            fh.write(payload)
        with open(prefix + "-response-headers.txt", "w", encoding="utf-8") as fh:
            fh.write(f"HTTP {resp.status} {resp.reason}\n")
            for key, value in resp.getheaders():
                fh.write(f"{key}: {value}\n")

        self.send_response(resp.status, resp.reason)
        for key, value in resp.getheaders():
            if key.lower() in ("content-length", "connection", "transfer-encoding"):
                continue
            self.send_header(key, value)
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def _reply(self, status, reason, payload):
        self.send_response(status, reason)
        self.send_header("Content-Type", "text/xml; charset=utf-8")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


if __name__ == "__main__":
    print(f"proxy on 127.0.0.1:{PORT} -> {sys.argv[2]} logging to {LOGDIR}", flush=True)
    if SUB_BODY is not None:
        print(f"substituting {SUB_RT} with {len(SUB_BODY)} bytes", flush=True)
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
