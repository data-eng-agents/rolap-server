#!/usr/bin/env python
"""Inventory Discover rowset answers from two XMLA servers, side by side.

    python scripts/xmla-rowset-inventory.py
    python scripts/xmla-rowset-inventory.py MDSCHEMA_ACTIONS MDSCHEMA_KPIS

Answers the question "what does the oracle actually return for this rowset" in
one shot, which is what decides whether our answer can be honest-and-empty or
needs a row. Durations matter because a rowset that needs a live query must not
be added to the schema-walk path.

No filtering or rewriting happens; this is a read-only comparison.
"""

import sys
import time
import urllib.error
import urllib.request
from xml.etree import ElementTree as ET

REFERENCE = "http://127.0.0.1:8080/emondrian/xmla"
OURS = "http://127.0.0.1:8081/xmla"
REF_USER = ("", "")          # eMondrian serves with no credentials
OUR_USER = ("studio", "s3cret")

DEFAULT_TYPES = [
    "DBSCHEMA_CATALOGS",
    "DBSCHEMA_COLUMNS",
    "DBSCHEMA_PROVIDER_TYPES",
    "DBSCHEMA_SCHEMATA",
    "DBSCHEMA_SOURCE_TABLES",
    "DBSCHEMA_TABLES",
    "DBSCHEMA_TABLES_INFO",
    "DISCOVER_ENUMERATORS",
    "DISCOVER_KEYWORDS",
    "DISCOVER_XML_METADATA",
    "MDSCHEMA_ACTIONS",
    "MDSCHEMA_FUNCTIONS",
    "MDSCHEMA_KPIS",
    "MDSCHEMA_MEASUREGROUP_DIMENSIONS",
    # already served here, for parity checking
    "MDSCHEMA_LEVELS",
    "MDSCHEMA_SETS",
]

HEADERS = {
    "Content-Type": "text/xml; charset=utf-8",
    "SOAPAction": '"urn:schemas-microsoft-com:xml-analysis:Discover"',
}


def body(request_type: str) -> bytes:
    return (
        '<?xml version="1.0" encoding="UTF-8"?>'
        '<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">'
        "<soap:Body><Discover "
        'xmlns="urn:schemas-microsoft-com:xml-analysis">'
        f"<RequestType>{request_type}</RequestType>"
        "<Restrictions><RestrictionList><CUBE_NAME>Sales</CUBE_NAME>"
        "</RestrictionList></Restrictions>"
        '<Properties><PropertyList><Catalog>FoodMart</Catalog>'
        "</PropertyList></Properties></Discover></soap:Body></soap:Envelope>"
    ).encode()


def ask(url, user, request_type, timeout=120):
    request = urllib.request.Request(url, data=body(request_type), headers=HEADERS)
    start = time.monotonic()
    try:
        if user[0]:
            import base64

            token = base64.b64encode(f"{user[0]}:{user[1]}".encode()).decode()
            request.add_header("Authorization", f"Basic {token}")
        with urllib.request.urlopen(request, timeout=timeout) as response:
            payload = response.read()
    except urllib.error.HTTPError as error:
        payload = error.read() if error.fp else b""
    except OSError as error:
        print(f"  ERROR {error}")
        return None, 0.0
    elapsed = time.monotonic() - start
    return payload, elapsed


def rows(payload):
    ns = "{urn:schemas-microsoft-com:xml-analysis:rowset}"
    root = ET.fromstring(payload)
    out = []
    for row in root.iter(f"{ns}row"):
        out.append({child.tag.rsplit('}', 1)[-1]: (child.text or "") for child in row})
    return out


def parse_rows(payload):
    ns = "{urn:schemas-microsoft-com:xml-analysis:rowset}"
    root = ET.fromstring(payload)
    out = []
    for row in root.iter(f"{ns}row"):
        out.append({child.tag.rsplit('}', 1)[-1]: (child.text or "") for child in row})
    return out


def main():
    types = sys.argv[1:] or DEFAULT_TYPES
    for request_type in types:
        print(f"== {request_type}")
        for label, url, user in (
            ("emondrian", REFERENCE, REF_USER),
            ("ours", OURS, OUR_USER),
        ):
            payload, elapsed = ask(url, user, request_type)
            if payload is None:
                print(f"  {label:<9} unreachable")
                continue
            try:
                parsed = parse_rows(payload)
            except ET.ParseError as error:
                print(f"  {label:<9} unparseable ({error}) {len(payload)} B")
                continue
            kind = "empty" if not parsed else ""
            print(f"  {label:<9} {len(parsed):>4} rows {kind:<5} "
                  f"{len(payload):>8} B {elapsed*1000:6.0f} ms")
            if parsed:
                print(f"      columns: {', '.join(sorted(parsed[0]))}")
                for row in parsed[:2]:
                    summary = ", ".join(f"{k}={v}" for k, v in list(row.items())[:8])
                    print(f"      {summary[:160]}")


if __name__ == "__main__":
    main()
