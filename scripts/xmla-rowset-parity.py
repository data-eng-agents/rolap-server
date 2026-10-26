"""Compare a rolap-server Discover conversation against the eMondrian control.

    python scripts/xmla-rowset-parity.py <ours-logdir> <oracle-logdir>

Answers "did we answer the same calls the oracle answers, with the same
shape?" after an Excel probe run through `scripts/xmla-proxy.py` on both
servers. The request sequences are compared as multisets of RequestTypes, so a
client that retries after a 401 challenge does not read as a difference.

Body *bytes* are reported rather than asserted equal: a difference is worth
eyeballing (it is usually a value like LAST_SCHEMA_UPDATE, which is a live
clock, not a shape). Report only; this is a diagnostic, not a test.
"""

import re
import sys
import os
from collections import Counter

RT_RE = re.compile(r"<RequestType>([^<]*)</RequestType>")


def sequence(logdir):
    """[(n, request_type, bytes, rows)] for every request in a log directory."""
    out = []
    for name in sorted(os.listdir(logdir)):
        match = re.match(r"^(\d{3})-request\.xml$", name)
        if not match:
            continue
        number = int(match.group(1))
        body = open(os.path.join(logdir, name), "rb").read()
        request_type = RT_RE.search(body.decode("utf-8", "replace"))
        response_path = os.path.join(logdir, "%03d-response.xml" % number)
        if os.path.exists(response_path):
            payload = open(response_path, "rb").read()
        else:
            payload = b""
        rows = len(re.findall(rb"<row>", payload))
        out.append((number, request_type.group(1) if request_type else None, len(payload), rows))
    return out


def main():
    ours_log, oracle_log = sys.argv[1], sys.argv[2]
    ours = sequence(ours_log)
    oracle = sequence(oracle_log)

    ours_calls = Counter(rt for _, rt, _, _ in ours if rt)
    oracle_calls = Counter(rt for _, rt, _, _ in oracle if rt)

    print("== calls the oracle answered, per rowset")
    only_oracle = oracle_calls - ours_calls
    only_ours = ours_calls - oracle_calls
    if not only_oracle and not only_ours:
        print("   identical multiset of %d calls" % sum(ours_calls.values()))
    else:
        for request_type, count in sorted(only_oracle.items()):
            print("   MISSING from ours: %s (x%d)" % (request_type, count))
        for request_type, count in sorted(only_ours.items()):
            print("   EXTRA in ours    : %s (x%d)" % (request_type, count))

    print("== per-rowset answer sizes")
    ours_by = {}
    oracle_by = {}
    for number, rt, size, rows in ours:
        if rt:
            ours_by.setdefault(rt, []).append((number, size, rows))
    for number, rt, size, rows in oracle:
        if rt:
            oracle_by.setdefault(rt, []).append((number, size, rows))
    for rt in sorted(set(ours_by) | set(oracle_by)):
        o = ours_by.get(rt, [])
        r = oracle_by.get(rt, [])
        o_rows = {rows for _, _, rows in o}
        r_rows = {rows for _, _, rows in r}
        o_sizes = {size for _, size, _ in o}
        r_sizes = {size for _, size, _ in r}
        verdict = "same" if (o_rows == r_rows and o_sizes == r_sizes) else "DIFFERS"
        print("   %-28s rows ours=%s oracle=%s  bytes ours=%s oracle=%s  %s"
              % (rt, sorted(o_rows), sorted(r_rows), sorted(o_sizes), sorted(r_sizes), verdict))


if __name__ == "__main__":
    main()
