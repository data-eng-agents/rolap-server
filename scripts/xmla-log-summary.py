#!/usr/bin/env python
"""Summarize a log directory written by scripts/xmla-proxy.py.

Raw request/response XML is the evidence, but the first question is always
"what sequence did the client send, and where did it stop?". Answering that by
opening files one at a time is slow and easy to get wrong, because a 401
challenge doubles every entry.

    python scripts/xmla-log-summary.py %TEMP%\\prox-bisect

Each line is one request/response pair:

    021  Discover  DISCOVER_SCHEMA_ROWSETS  <-substituted  22 830 B

`<-substituted` marks an answer the proxy replayed instead of forwarding, which
is what makes a bisect run readable. 401 challenges are collapsed by default:
the harness answers `auth_scheme=none` once before the Basic retry, so the same
call appears twice and the first copy carries no information about the client's
intent.

Options
-------
    --all              include the 401 challenge copies
    --restrictions     print the <RestrictionList> of each Discover
    --tails            print the last 200 bytes of each fault response
"""

import os
import re
import sys

LOG_DIR = sys.argv[1]
SHOW_ALL = "--all" in sys.argv
SHOW_RESTRICTIONS = "--restrictions" in sys.argv
SHOW_TAILS = "--tails" in sys.argv

RT_RE = re.compile(rb"<RequestType>([^<]+)</RequestType>")
STMT_RE = re.compile(rb"<Statement>([^<]*)</Statement>")
RESTRICT_RE = re.compile(rb"<RestrictionList>(.*?)</RestrictionList>", re.S)
FAULT_RE = re.compile(rb"<faultstring>([^<]*)</faultstring>", re.S)
ROWS_RE = re.compile(rb"<row>")

entries = sorted(
    name[:-len("-request.xml")]
    for name in os.listdir(LOG_DIR)
    if name.endswith("-request.xml")
)

for stem in entries:
    base = os.path.join(LOG_DIR, stem)
    with open(base + "-request.xml", "rb") as fh:
        request = fh.read()

    response_path = base + "-response.xml"
    response = b""
    if os.path.exists(response_path):
        with open(response_path, "rb") as fh:
            response = fh.read()

    # The challenge copy: our server answers 401 before accepting Basic auth.
    if not SHOW_ALL:
        status = ""
        headers_path = base + "-response-headers.txt"
        if os.path.exists(headers_path):
            with open(headers_path, "r", encoding="utf-8") as fh:
                status = fh.readline().strip()
        if " 401 " in status:
            continue
        if b"authentication required" in response and not response.startswith(b"<?xml"):
            continue

    rt_match = RT_RE.search(request)
    if rt_match:
        kind = "Discover"
        label = rt_match.group(1).decode()
    elif STMT_RE.search(request):
        kind = "Execute"
        statement = STMT_RE.search(request).group(1).decode(errors="replace")
        label = statement.strip().splitlines()[0][:60] if statement.strip() else "<empty>"
    else:
        kind = "Other"
        label = "(no RequestType/Statement)"

    already = "  <-substituted" if os.path.exists(base + "-substituted.txt") else ""
    fault_match = FAULT_RE.search(response)
    fault = f"  FAULT: {fault_match.group(1).decode(errors='replace')}" if fault_match else ""
    rows = len(ROWS_RE.findall(response))

    print(f"{stem}  {kind:<8} {label}{already}  {len(response):>6} B  {rows:>3} rows{fault}")

    if SHOW_RESTRICTIONS and rt_match:
        restriction = RESTRICT_RE.search(request)
        if restriction and restriction.group(1).strip():
            print(f"        restrictions: {restriction.group(1).decode(errors='replace')}")

    if SHOW_TAILS and fault_match:
        print(f"        {response[-200:].decode(errors='replace')!r}")
